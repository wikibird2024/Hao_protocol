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

## Several hosts and wireless links (spec 0.6)

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| A host is its link + `src`; responses go back on the arrival link; events go on every open link (OI-5, 2026-11-28) | A board on USB and BLE at once had two hosts with address `0x00`: replies and the reply cache mixed them up | MAVLink routing (remember the link of each sender) | One host per device; a gateway program in front of the board |
| Host addresses `0x00` + `0xE0`-`0xFE`; devices `0x01`-`0xDF` (OI-5, 2026-11-28) | Two hosts on one shared link (an MQTT broker) need different addresses; 223 device addresses are still plenty | MAVLink: ground stations count down from 255, vehicles up from 1 | Host address only `0x00`; a host id field in the header (changes the frame) |
| At least 2 host slots; full → reuse the oldest slot without an armed watchdog or a running job, else `busy` (OI-5, 2026-11-28) | Fixed RAM, no malloc; a host in control, or one waiting for a job result, is never pushed out by a newcomer | — | Dropping the oldest slot even when armed (would silently disarm a host's safety) |
| One watchdog per host slot; any armed one running out → StopAll + Fault with the host address (OI-6, 2026-11-28) | With one shared watchdog, the PC's heartbeats kept the board moving after the phone that drove it was gone. Stricter, never weaker | ArduPilot GCS failsafe (only the controlling GCS counts) | One shared watchdog; one "owner" host (needs a lock message and a takeover rule) |
| First arm needs a Heartbeat with a response (OI-6, 2026-11-28) | A no_reply or broadcast Heartbeat cannot report `busy`: the host would think it is protected | — | Trusting a no_reply arm |
| BLE: own service and characteristic UUIDs; one characteristic, write + notify; ATT_MTU ≥ 247 asked (OI-7, 2026-11-28) | The shape is proven; own ids keep serial-over-BLE apps away | MCUmgr SMP over BLE | Nordic UART Service ids (other apps would connect); two characteristics (no gain) |
| Byte timeout 1 s on network and BLE links (OI-7, 2026-11-28) | A frame split over BLE packets can arrive more than 100 ms apart | — | 100 ms on every link |
| Wireless links: BLE pairing required, TLS on networks; no crypto of our own (OI-8, 2026-11-28) | The links already have tested security; home-made crypto is easy to get wrong | MAVLink, PX4 signing notes | Encrypting frames in v1 |
| Flag bit 3 and a 13-byte trailer inside the payload kept for signing in 1.1 (OI-8, 2026-11-28) | Fixing the layout now stops another feature from taking the bit; inside the payload, the receiver and CRC stay as they are | MAVLink 2 signing (link id, 48-bit timestamp, 48-bit SHA-256 signature) | Trailer after the CRC (old receivers would see junk); deciding the key setup now |
| Parameter type 10 `str`; write-only parameters for secrets (OI-9, 2026-11-28) | An ESP32 needs a WiFi name and password; a password must never be read back | MAVLink extended parameters; BLE write-only characteristics | A new message per text setting |
| Finding devices: BLE scan for the UUID, DNS-SD `_haolink._tcp`, Ping scan on RS-485 (OI-10, 2026-11-28) | Every link already has a standard way; GetInfo stays the real check | DNS-SD (RFC 6763), Modbus | A HaoLink discovery broadcast (broadcasts get no response) |
| Hosts pick a schema by `schema_crc`; no schema download in v1 (OI-11, 2026-11-28) | The app ships the schema files; a download message can come later in the free ids | MAVLink component metadata (cache by CRC) | GetSchema now (flash space, chunking, compression) |
| Receivers keep max_payload small; a host uses the device's GetInfo value (Part 1 §12 rule 1, 2026-11-28) | A damaged length makes a receiver wait for up to max_payload + 20 bytes before the CRC check; with a 64 KB limit and steady traffic the byte timeout never fires, so answers arrive long after the host gave up. Shown by the host test `damaged_length_holds_at_most_max_payload` | — | A header CRC (changes the frame); resetting the receiver on every retry (could drop a good frame) |
| Host gives up its partial frame before each retry, and pauses one byte timeout before the last retry; cache-lifetime formula + byte_timeout (Part 1 §9.3 rules 5-7, 2026-11-28) | The damaged-bytes test: a flipped length bit made the device wait for 276 bytes, 11 empty-Ping retries gave only 220, and their traffic kept the byte timeout from firing. Both table rows still fit the new formula (1.6 s ≤ 2 s, 10 s ≤ 10 s) | Modbus RTU silent gap | Byte stuffing (COBS; changes the frame); a whole-frame timeout (needs the link speed); scanning ahead for a later valid frame (would cut a real frame whose payload holds frame bytes) |
| MQTT topics left open as OI-12 (2026-11-28) | Not needed for the first bench tests; better to study Sparkplug B and Homie first | — | Guessing a topic layout now |

## Tools and first hardware

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Board library in C99; PC tools in Rust, written from the spec, not calling the C library (2026-11-28) | Two separate implementations check each other; Rust gives memory safety and one program file | — | Python host library (replaced: no longer planned); C everywhere (one bug would hit both sides) |
| C tests read the vectors as a C header made from `vectors/` by `tools/vectors_to_c.py` (2026-11-28) | No JSON parser in C; the header is made from the same JSON every library uses | — | A JSON parser in the C tests |
| First bench boards: ESP32-S3 and ESP32 (ESP-IDF), before STM32 (2026-11-28) | On hand; USB, BLE, WiFi and UART cover every link kind in the spec | — | Waiting for an STM32 board |
| C: link class `SHARED_BUS`; events wait in a small queue (default 4) and go out right after the device's own response on that bus (Part 1 §11, 2026-11-28) | The spec rule existed, the code did not. One queue for all bus links, entries tagged with their link, keeps RAM small (~180 B) | Modbus RTU (a slave speaks only when asked) | A queue per link (RAM × links); sending events on the bus at once (collisions) |
| Rust host sorts every frame of a read before returning the response (2026-11-28) | Found by the shared-bus test: a response and the event after it arrived in one read, and the host dropped the event. On a bus it always happens. Unit test `event_in_the_same_read_as_the_response_is_kept` | — | — |
| Desktop UI `haolink-ui` in egui, its own crate in the `host/` workspace (2026-11-29) | One Rust binary, no web stack; the library keeps only libc as a dependency | Rerun viewer (egui), Foxglove (panels) | Tauri/Electron (two languages, heavy); TUI (weak for tables); web + Web Serial (needs an async host; later, for outside developers) |
| UI: one worker thread opens the link and owns the `Host`; the UI only sends commands and reads updates (2026-11-29) | A timeout never freezes the window; the link never needs to be `Send` | — | Locking the `Host` from the UI thread |
| UI STOP and watchdog feed are sent from inside the link's read wait (10 ms slices), with no_reply (2026-11-29) | A STOP must not wait behind a request's retries (up to 9 s on TCP); no_reply never opens a second request (Part 1 §9.1). Then a StopAll with a response confirms it | — | Queueing STOP like other commands; broadcast StopAll (would stop other boards on a bus) |
| UI STOP cancels every command given before it; their frames and retries are refused (2026-11-29) | Nothing asked for before a STOP may run after it (a queued ParamSet could restart a motor). Test `stop_does_not_wait_behind_a_request_and_cancels_older_commands` | — | Letting queued commands run |
| UI: Esc is always STOP, even in a text field (2026-11-29) | A wrong STOP is safe; a missed STOP is not. One key that never changes meaning | QGroundControl usability test (people unsure of state) | Esc to close dialogs (then STOP would depend on focus) |
| UI watchdog fed by the worker, not tied to window repaints (2026-11-29) | A minimised window may stop repainting; that must not stop the board. A crash or pulled cable still stops feeding | — | Feeding only while the window repaints (false stops) |

## Proving it works (2026-11-28)

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Fuzz the C receiver and the whole device with libFuzzer + sanitizers; the device target also checks rules (StopAll always runs, responses go to a host on the arrival link, no event on a bus out of turn) | Crashes are found only by input nobody thought of; rule checks catch quiet wrong behaviour. Both checks were shown to catch a planted bug | Auterion fuzzing the MAVLink C parser (found a security bug) | Random tests only (already in `c/tests`, too narrow) |
| C and Rust receivers read the same 400 random noisy streams and must agree exactly (`host/tests/cross_check.rs`); C runs as a program, not linked | Two implementations written apart; any difference is a bug in one or in the spec. Shown to catch a planted bug | Differential testing | Linking the C library into Rust (they would no longer check each other) |
| Exchange rules checked as a model: TLA+ (`spec/model/Exchange.tla`) and a stdlib Python search of the same model (`tools/model_exchange.py`) in every check | Retries and the reply cache are where protocols break quietly. The model confirmed §11.1 and found OI-13 (UDP) | TLA+ at ZooKeeper (found bugs from unclear design text) | Only tests (cannot see every order of loss and retry) |
| Wireshark plugin generated from `schema/core.toml` by `tools/haolink_gen.py`; `haolink capture` records a link into a pcap file (USER0), records cut at quiet gaps | Every message and field decoded by name, never out of date; capturing sends nothing, so it is safe on a shared bus; junk and bad CRCs stay visible | — | A hand-written dissector (drifts from the schema); cutting records by the receiver (hides damaged frames) |
| Fake device link profiles: `--link` (wired, network, bus), `--chunk`, `--delay-ms` | Tries a link's shape (RS-485 turns, BLE pieces, a slow radio) on the PC before the board exists | — | Waiting for hardware |
| One script for every check (`tools/check_all.sh`); CI runs it on every push and with 10 min fuzzing per target every night | "Done means checked" without remembering nine commands; a missing tool shows as skipped, never as passed | — | — |

## Left out of v1 (room is kept)

| Feature | Why not now | Room kept by |
|---|---|---|
| Signing / encryption | Link security covers v1 (Part 0 §9); signing planned for 1.1 | flag bit 3 + Annex B layout |
| Frame fragmentation | Offset-based messages carry big data | — |
| Multi-hop routing | No need yet | src/dst addresses |
| Pipelined requests | Stop-and-wait is enough | reply cache can grow per txn |
