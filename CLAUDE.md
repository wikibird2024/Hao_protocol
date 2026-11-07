# CLAUDE.md

Guidance for Claude Code in this repo.

## What this repo is

**haolink**: Hao Tran's personal packet protocol (MCU ↔ PC, board ↔ board). It is a personal project that goes
with Hao across jobs: **no company code, names, opcodes or headers, ever.** Author: Hao Tran.
License: Apache-2.0.

## Rules

- **The frame is frozen** (`spec/frame.md`). Changing it needs Hao's explicit OK and a new version number.
- **Growth rules** (`spec/evolution.md`): fields are only added at the end; ids, fields and codes are
  never reused; reserved bits stay 0.
- **`vectors/` is the contract.** Every library (Python, C, later C++) must pass every vector. A behaviour
  change starts with a new vector. Vectors come from `tools/make_vectors.py`, which uses only stdlib +
  zlib and never the libraries it tests.
- **Spec first:** change the spec, then the vectors, then the code. A new decision gets a row in `docs/decisions.md`.
- **Safety:** StopAll is never refused and always runs; the heartbeat watchdog → safe state. Never weaken them.
- **C** (`c/`): C99, no malloc, no HAL, no OS. Style: `~/.claude/rules/c-code-style.md`: public functions
  `HaoLink_Verb()`, everything else snake_case, macros and enum values `HAOLINK_`. Message ids:
  `HAOLINK_MSG_<NAME>`. Builds with `-std=c99 -Wall -Wextra -Wpedantic -Werror`.
- **Python** (`python/`): a uv project; pytest.
- **Ports** compile against public vendor code only (ST's public HAL/CMSIS repos), never a company project's headers.
- Hardware-only behaviour: mark it ⚪ until it has been checked on a real board.

## Build and test (as phases land)

```sh
python3 tools/make_vectors.py          # regenerate vectors/ (must be byte-identical when nothing changed)
cd python && uv run pytest -q          # Python library
make -C c/tests                        # C library host tests
```
