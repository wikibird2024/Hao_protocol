#!/usr/bin/env python3
"""Explores every state of the HaoLink request exchange, like TLC does for spec/model/Exchange.tla
(same actions, same constants), and checks the two safety rules:

  AtMostOnce   a repeat-unsafe request never runs twice on the device
  RightAnswer  the host never takes another request's response as its own

  python3 tools/model_exchange.py          run the three cases; exit 1 if one ends unexpectedly
  python3 tools/model_exchange.py --trace  also print the shortest path to each violation

Stdlib only. A second, independent check of the TLA+ model; run TLC for the real one."""
import argparse
import sys
from collections import deque
from typing import NamedTuple, Optional

REQUESTS = 3
MAX_RETRIES = 2
TXN_SPACE = 8


class State(NamedTuple):
    current: int           # host's request now; REQUESTS + 1 = finished
    txn: int
    tries: int
    to_device: tuple       # frames on the way: (req, txn)
    to_host: tuple         # responses on the way: (req, txn)
    cache: tuple           # (valid, req, txn)
    runs: tuple            # runs[r - 1]: times the device ran request r
    wrong_answer: bool


def start():
    return State(1, 0, 0, (), (), (False, 0, 0), (0,) * REQUESTS, False)


def remove_at(items, index):
    return items[:index] + items[index + 1:]


def next_indexes(items, reorder):
    if not items:
        return []
    return list(range(len(items))) if reorder else [0]


def next_request(state):
    return state._replace(current=state.current + 1, txn=(state.txn + 1) % TXN_SPACE, tries=0)


def is_older(txn, last_txn):
    """Serial-number order (RFC 1982): txn is behind last_txn by less than half the space."""
    return 0 < (last_txn - txn) % TXN_SPACE < TXN_SPACE // 2


def successors(state, reorder, cache_safe, drop_older):
    """Yields (action name, next state) for every action of Exchange.tla's Next."""
    waiting = state.current <= REQUESTS
    if waiting and state.tries <= MAX_RETRIES:
        yield "HostSends", state._replace(to_device=state.to_device + ((state.current, state.txn),),
                                          tries=state.tries + 1)
    if waiting and state.tries == MAX_RETRIES + 1:
        yield "HostGivesUp", next_request(state)
    for index in next_indexes(state.to_host, reorder):
        req, txn = state.to_host[index]
        after = state._replace(to_host=remove_at(state.to_host, index))
        if waiting and state.tries > 0 and txn == state.txn:
            after = next_request(after)._replace(wrong_answer=state.wrong_answer or req != state.current)
        yield f"HostReceives{(req, txn)}", after
    for index in next_indexes(state.to_device, reorder):
        req, txn = state.to_device[index]
        after = state._replace(to_device=remove_at(state.to_device, index))
        valid, cached_req, cached_txn = state.cache
        if valid and cached_txn == txn:
            after = after._replace(to_host=after.to_host + ((cached_req, cached_txn),))
        elif drop_older and valid and is_older(txn, cached_txn):
            pass  # the candidate fix: a late copy of an older request is dropped, not run
        else:
            runs = list(state.runs)
            runs[req - 1] += 1
            after = after._replace(runs=tuple(runs), cache=(True, req, txn), to_host=after.to_host + ((req, txn),))
        yield f"DeviceReceives{(req, txn)}", after
    for index in range(len(state.to_device)):
        yield f"LoseToDevice{state.to_device[index]}", state._replace(to_device=remove_at(state.to_device, index))
    for index in range(len(state.to_host)):
        yield f"LoseToHost{state.to_host[index]}", state._replace(to_host=remove_at(state.to_host, index))
    valid, cached_req, cached_txn = state.cache
    if valid:
        is_allowed = (not cache_safe) or (state.current > cached_req and
                                          all(frame[0] > cached_req for frame in state.to_device))
        if is_allowed:
            yield "CacheExpires", state._replace(cache=(False, cached_req, cached_txn))


def broken_rule(state):
    if any(count > 1 for count in state.runs):
        return "AtMostOnce"
    if state.wrong_answer:
        return "RightAnswer"
    return None


def explore(reorder, cache_safe, drop_older):
    """Breadth-first over every reachable state. Returns (states seen, broken rule, path) - the path is
    the shortest list of actions to the first broken rule, or None."""
    first = start()
    parents: dict[State, Optional[tuple[State, str]]] = {first: None}
    queue = deque([first])
    while queue:
        state = queue.popleft()
        rule = broken_rule(state)
        if rule:
            path = []
            link = parents[state]
            while link is not None:
                state, action = link
                path.append(action)
                link = parents[state]
            return len(parents), rule, list(reversed(path))
        for action, after in successors(state, reorder, cache_safe, drop_older):
            if after not in parents:
                parents[after] = (state, action)
                queue.append(after)
    return len(parents), None, None


CASES = [
    # name, reorder, cache_safe, drop_older, expected broken rule, what it means
    ("stream", False, True, False, None, "UART/TCP/BLE/MQTT with the §11.1 lifetime: safe"),
    ("short_cache", False, False, False, "AtMostOnce", "cache shorter than the retries: runs twice (why §11.1)"),
    ("udp", True, True, False, "AtMostOnce", "frames overtake each other: a late copy runs again (OI-13)"),
    ("udp_fixed", True, True, True, None, "OI-13 candidate: drop a request older than the cached txn"),
]


def main(argv=None):
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--trace", action="store_true", help="print the shortest path to each violation")
    args = parser.parse_args(argv)
    is_as_expected = True
    for name, reorder, cache_safe, drop_older, expected, meaning in CASES:
        count, rule, path = explore(reorder, cache_safe, drop_older)
        mark = "as expected" if rule == expected else "UNEXPECTED"
        is_as_expected = is_as_expected and rule == expected
        print(f"{name:12} {count:7} states  broken: {rule or 'none':11} {mark:11} {meaning}")
        if args.trace and path:
            for step, action in enumerate(path, 1):
                print(f"    {step:2}. {action}")
    return 0 if is_as_expected else 1


if __name__ == "__main__":
    sys.exit(main())
