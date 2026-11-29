---------------------------- MODULE Exchange ----------------------------
(***************************************************************************)
(* HaoLink request exchange (Part 1 §9): one host, one device, a link that *)
(* loses frames. The host resends the identical frame on timeout; the      *)
(* device keeps its last response (the reply cache) and answers a repeat   *)
(* from it instead of running the request again.                           *)
(*                                                                         *)
(* Every request is repeat-unsafe here (the hard case: Spray, Reset).      *)
(* `req` in a frame is a ghost field for checking only; the real frame     *)
(* carries only `txn`.                                                     *)
(*                                                                         *)
(* Safety properties checked by TLC:                                       *)
(*   AtMostOnce   a request never runs twice on the device                 *)
(*   RightAnswer  the host never takes another request's response as its   *)
(*                own                                                      *)
(*                                                                         *)
(* Constants:                                                              *)
(*   Requests     how many requests the host sends                         *)
(*   MaxRetries   resends after the first try (Part 1 §11.1: 2)            *)
(*   TxnSpace     txn values before wrapping (real: 65536)                 *)
(*   Reorder      TRUE: frames may overtake each other (UDP)               *)
(*                FALSE: order kept (UART, TCP, BLE, MQTT)                 *)
(*   DropOlder    TRUE: the device drops a request whose txn is behind the *)
(*                cached txn (serial-number order, RFC 1982): the OI-13    *)
(*                candidate fix for links that reorder                     *)
(*   CacheSafe    TRUE: the cache lives until the host is done with the    *)
(*                request and no copy of it or an older one is still on    *)
(*                the way: what the lifetime formula of §11.1 guarantees   *)
(*                on a link with a bounded delay. FALSE: the cache may     *)
(*                expire at any time.                                      *)
(*                                                                         *)
(* Run: java -cp tla2tools.jar tlc2.TLC -config Exchange_stream.cfg        *)
(*      Exchange.tla  (the four .cfg files; tools/model_exchange.py says   *)
(*      which ones must pass and which must find a violation)              *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS Requests, MaxRetries, TxnSpace, Reorder, CacheSafe, DropOlder

VARIABLES
    current,    \* the host's request now (1..Requests; Requests+1 = finished)
    txn,        \* its txn
    tries,      \* frames sent for it so far
    toDevice,   \* frames on the way to the device: <<[req, txn]>>
    toHost,     \* responses on the way to the host: <<[req, txn]>>
    cache,      \* the device's reply cache: [valid, req, txn]
    runs,       \* runs[r]: how many times the device ran request r
    wrongAnswer \* TRUE once the host took a response that was not for its request

vars == <<current, txn, tries, toDevice, toHost, cache, runs, wrongAnswer>>

Range(seq) == {seq[i] : i \in 1..Len(seq)}
RemoveAt(seq, i) == SubSeq(seq, 1, i - 1) \o SubSeq(seq, i + 1, Len(seq))
\* Which frames the receiver may take next: only the oldest, unless the link reorders.
NextIndexes(seq) == IF Len(seq) = 0 THEN {} ELSE IF Reorder THEN 1..Len(seq) ELSE {1}
\* t is behind last by less than half the txn space.
IsOlder(t, last) == LET gap == (last - t + TxnSpace) % TxnSpace IN gap > 0 /\ gap < TxnSpace \div 2

Init ==
    /\ current = 1
    /\ txn = 0
    /\ tries = 0
    /\ toDevice = <<>>
    /\ toHost = <<>>
    /\ cache = [valid |-> FALSE, req |-> 0, txn |-> 0]
    /\ runs = [r \in 1..Requests |-> 0]
    /\ wrongAnswer = FALSE

Waiting == current <= Requests

(* The first try, or a retry after a timeout. A timeout may come at any time:
   a response can be late, not only lost. The retry is the identical frame. *)
HostSends ==
    /\ Waiting
    /\ tries <= MaxRetries
    /\ toDevice' = Append(toDevice, [req |-> current, txn |-> txn])
    /\ tries' = tries + 1
    /\ UNCHANGED <<current, txn, toHost, cache, runs, wrongAnswer>>

NextRequest ==
    /\ current' = current + 1
    /\ txn' = (txn + 1) % TxnSpace
    /\ tries' = 0

(* Every try ran out: the host reports the error and goes on with a new txn. *)
HostGivesUp ==
    /\ Waiting
    /\ tries = MaxRetries + 1
    /\ NextRequest
    /\ UNCHANGED <<toDevice, toHost, cache, runs, wrongAnswer>>

(* Part 1 §9.2: a response matches the open request by txn (src and msg_id are
   the same here). Anything else is dropped. *)
HostReceives ==
    \E i \in NextIndexes(toHost) :
        LET response == toHost[i] IN
        /\ toHost' = RemoveAt(toHost, i)
        /\ IF Waiting /\ tries > 0 /\ response.txn = txn
           THEN /\ NextRequest
                /\ wrongAnswer' = (wrongAnswer \/ response.req # current)
           ELSE UNCHANGED <<current, txn, tries, wrongAnswer>>
        /\ UNCHANGED <<toDevice, cache, runs>>

(* Part 1 §9.4: a repeat of the cached txn is answered from the cache;
   anything else runs and replaces the cache. *)
DeviceReceives ==
    \E i \in NextIndexes(toDevice) :
        LET request == toDevice[i] IN
        /\ toDevice' = RemoveAt(toDevice, i)
        /\ IF cache.valid /\ cache.txn = request.txn
           THEN /\ toHost' = Append(toHost, [req |-> cache.req, txn |-> cache.txn])
                /\ UNCHANGED <<cache, runs>>
           ELSE IF DropOlder /\ cache.valid /\ IsOlder(request.txn, cache.txn)
           THEN UNCHANGED <<toHost, cache, runs>>
           ELSE /\ runs' = [runs EXCEPT ![request.req] = @ + 1]
                /\ cache' = [valid |-> TRUE, req |-> request.req, txn |-> request.txn]
                /\ toHost' = Append(toHost, [req |-> request.req, txn |-> request.txn])
        /\ UNCHANGED <<current, txn, tries, wrongAnswer>>

LoseToDevice ==
    \E i \in 1..Len(toDevice) :
        /\ toDevice' = RemoveAt(toDevice, i)
        /\ UNCHANGED <<current, txn, tries, toHost, cache, runs, wrongAnswer>>

LoseToHost ==
    \E i \in 1..Len(toHost) :
        /\ toHost' = RemoveAt(toHost, i)
        /\ UNCHANGED <<current, txn, tries, toDevice, cache, runs, wrongAnswer>>

(* The cache lifetime runs out. *)
CacheExpires ==
    /\ cache.valid
    /\ CacheSafe => (/\ current > cache.req
                     /\ \A f \in Range(toDevice) : f.req > cache.req)
    /\ cache' = [cache EXCEPT !.valid = FALSE]
    /\ UNCHANGED <<current, txn, tries, toDevice, toHost, runs, wrongAnswer>>

Next ==
    \/ HostSends \/ HostGivesUp \/ HostReceives \/ DeviceReceives
    \/ LoseToDevice \/ LoseToHost \/ CacheExpires

Spec == Init /\ [][Next]_vars

TypeOK ==
    /\ current \in 1..(Requests + 1)
    /\ txn \in 0..(TxnSpace - 1)
    /\ tries \in 0..(MaxRetries + 1)
    /\ runs \in [1..Requests -> Nat]

AtMostOnce == \A r \in 1..Requests : runs[r] <= 1
RightAnswer == ~wrongAnswer

=============================================================================
