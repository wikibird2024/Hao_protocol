# HaoLink design decisions

Author: Hao Tran

Why HaoLink looks the way it does. One row per decision: what we chose, why, where the idea comes from,
and what we turned down. Add a row whenever a choice is made; never delete one (mark it replaced).

## Name

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Name **HaoLink** (Hao Link Protocol, HLP); spec ids HLS-0…3; C prefix `HaoLink_` / `HAO_LINK_` (2026-11-08) | Short, says what it is (a link between PC, boards, sub-boards), used in the first commit, pairs with HVTT | — | "Hao protocol" (generic, long prefix), HMP (too generic), HVP ("versatile" says nothing) |

## Frame

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Magic `A5 5A` | `0xFF`/`0x00` are the usual junk bytes (idle line, erased flash) | common practice | `FF 55` (matches junk often) |
| Version byte | A host can tell frame versions apart | MAVLink (`FD` vs `FE`) | No version |
| Fixed 16-byte header | Payload starts 4-byte aligned; one layout for every kind | Pigweed / SMP fixed headers | Separate request/reply layouts |
| u16 length, u16 msg id | Room for 64 KB chunks and 65 k messages; never too small | — | u8 sizes |
| src + dst address | Boards behind a main board, RS-485 buses | MAVLink sys/comp id, Modbus address | No address |
| txn id, cached reply | Retries are safe; a "start" never runs twice | eRPC / pw_rpc call id | Matching replies by opcode |
| Status byte in the header | Every response has a result, even with no payload | SMP `rc` | Status inside the payload |
| Request / response / event kinds | Boards push faults, logs and job-done | BLE ATT notify, SMP | Polling only |
| CRC-32 (zlib) over all but magic | Catches far more errors than sum8 or CRC-16; same CRC on PC (`zlib`) and MCU | Ethernet, PNG | sum8 (1 in 256 misses), CRC-16 (weaker beyond 4 KB) |
| One CRC, no header CRC | Simpler; max_payload + byte timeout bound a bad length | MAVLink | Separate header CRC |
| Reserved bits/bytes = 0 | Lets the frame grow without a new version | USB, BLE | No spare room |
| No byte stuffing (COBS/SLIP) | magic + length + CRC + rescan resyncs well enough | MAVLink | COBS (a second encode/decode step) |

## Behaviour

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Stop-and-wait (1 open request per device) | A 1-entry reply cache is then enough; simple and correct | Modbus | Pipelining (later, if speed needs it) |
| Long jobs: `accepted` + `JobDone` | Never block a response for seconds | SMP, async RPC | Long timeouts |
| Heartbeat watchdog → StopAll + Fault | Lost link = safe state | MAVLink heartbeat, failsafe | Trusting the link |
| Random starting txn + 2 s reply-cache lifetime (2026-11-07 review; the 2 s is now the UART/USB value, see OI-1 row) | A restarted host reused txn 1, hit the old cache entry, and its real command was skipped | design review | No expiry; txn always from 0 |
| "Last job" cache entry; resend the request to recover a lost JobDone (2026-11-07 review) | Events have no ack: a lost JobDone lost the result for good | design review | Acknowledged events; a new GetJobStatus message |
| Timeout, retries and reply-cache lifetime set per link; lifetime ≥ (retries + 1) × timeout (OI-1, 2026-11-08) | A fixed 2 s cache let a slow WiFi/MQTT retry run a command twice | CoAP EXCHANGE_LIFETIME (RFC 7252 §4.8.2) | One value for all links; device reporting its cache time in GetInfo |
| Cache only repeat-unsafe requests; every message marked repeat-safe ✔ or ✘ (OI-2, 2026-11-08) | Caching every response cost up to 2 × max_payload of RAM per sender | CoAP / LWIG: relax duplicate checks for idempotent requests | Caching every response |
| Each frame written in one piece; logs as `Log` events or on another port (OI-4, 2026-11-08) | A printf in the middle of a frame broke it | Pigweed pw_hdlc (logs on their own address) | Text-safe frames (base64 + newline, as Zephyr SMP console): +33 % size, changes the frame |
| One running job per source; a second one → `busy` (2026-11-07 review) | Defines what happens during a job; other requests still served | design review | Blocking all requests during a job |
| StopAll runs whatever its reserved bits or payload (2026-11-07 review) | "Never refused" beat "reserved bit set → unsupported"; safety wins | design review | Refusing a malformed StopAll |
| Shared half-duplex bus: events only right after the device's own response (2026-11-07 review) | Unrequested events collide on RS-485 multi-drop | design review; Modbus master/slave | Events off on buses |
| Rule 2.7 covers `bytes` only (2026-11-07 review) | A `str` has its own length, so GetInfo can still grow after `name` | design review | Freezing every message that ends in a `str` |
| StopAll always runs, broadcast OK | Safety beats everything | e-stop practice | — |
| Event counter in txn | The host sees lost events and reboots | MAVLink seq | No counter |
| Upgrade by offset + whole-image CRC | Retries and resume are harmless | MCUmgr / SMP image upload | Sequence-numbered chunks |

## Payload

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Packed little-endian fields | Fast, no library, easy in C | MAVLink | Protobuf / nanopb (code size, a second toolchain) |
| Fields added only at the end; missing = 0, extra ignored | Old and new keep working together | MAVLink 2 extensions, truncation | Version per message |
| schema_crc in GetInfo | Finds a firmware/schema mismatch at connect | MAVLink `CRC_EXTRA` | No check |
| Streaming: batch samples with one base time + period (OI-3, informative, 2026-11-08) | One sample per frame spends 56 % of the link on overhead | SenML base time (RFC 8428) | One sample per event |
| Code generator **last** (replaced 2026-11-21 by the schema rows below) | First prove the frame on hardware; write the first messages by hand | — | Generator first |

## Schema

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| A TOML schema is the single source of message ids, fields, codes and flags; Markdown keeps the behaviour rules (Part 4, 2026-11-21) | C, Python, the spec and other projects each kept their own copy, and the copies drift. The frame code still waits for hardware; only tables are generated | MAVLink XML message definitions, DroneCAN DSDL | YAML (needs PyYAML, breaks "tools use stdlib only", guesses types: `no` → false); JSON (no comments, no hex); Python as data (code, not language-neutral); parsing the Markdown tables (fragile); an own DSL (needs a parser) |
| Generated tables sit inside the spec between `<!-- haolink:... -->` markers (2026-11-21) | People read one document with rules and fields side by side; `--check` catches stale tables | Rust/C header generators with "do not edit" blocks | A separate generated reference file for the core (readers would jump between two files) |
| schema_crc = CRC-32 of the schemas as canonical JSON with `doc` text removed (Part 4 §6, 2026-11-21) | Fixing a typo in a meaning must not warn "firmware and schema differ"; any wire change must | MAVLink `CRC_EXTRA` | CRC of the raw file (comments and spacing would change it) |
| Only C gets generated code; Python reads the TOML with `tomllib` (2026-11-21) | One less generated file to keep in step | — | Generated Python tables |
| Project schemas live in the project's own repo and pin HaoLink by git tag (2026-11-21) | No company names, ids or messages in this repo, ever | — | One shared registry of all projects |
| Enums only `u8` / `u16` (2026-11-21) | A C enum is an `int`; u32 codes above `0x7FFFFFFF` do not fit in C99 | — | u32 enums |

## Test vectors

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Vectors as JSON in four files: crc, frames, receiver streams, payloads (2026-11-22) | Any language reads JSON; one file per layer keeps a failure easy to place | Wycheproof, MAVLink test messages | Plain text lines (needs its own parser); one big file |
| Stream vectors count only framing checks (`crc_errors`, `bad_headers`), not GetStats counters (2026-11-22) | Byte timeouts and reserved bits are the device's job (Part 1 §8.3); mixing them in would test two layers at once | — | Using `rx_bad_frames` directly |
| `make_vectors.py` asserts the Part 1 Annex A bytes, worked out by hand (2026-11-22) | A check that does not come from the same code that makes the vectors | — | Trusting the generator alone |

## Left out of v1 (room is kept)

| Feature | Why not now | Room kept by |
|---|---|---|
| Signing / encryption | TLS covers network links; USB/UART are local | reserved flag bits |
| Frame fragmentation | Offset-based messages carry big data | — |
| Multi-hop routing | No need yet | src/dst addresses |
| Pipelined requests | Stop-and-wait is enough | reply cache can grow per txn |
