# haolink design decisions

Author: Hao Tran

Why haolink looks the way it does. One row per decision: what we chose, why, where the idea comes from,
and what we turned down. Add a row whenever a choice is made; never delete one (mark it replaced).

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
| StopAll always runs, broadcast OK | Safety beats everything | e-stop practice | — |
| Event counter in txn | The host sees lost events and reboots | MAVLink seq | No counter |
| Upgrade by offset + whole-image CRC | Retries and resume are harmless | MCUmgr / SMP image upload | Sequence-numbered chunks |

## Payload

| Decision | Why | Idea from | Turned down |
|---|---|---|---|
| Packed little-endian fields | Fast, no library, easy in C | MAVLink | Protobuf / nanopb (code size, a second toolchain) |
| Fields added only at the end; missing = 0, extra ignored | Old and new keep working together | MAVLink 2 extensions, truncation | Version per message |
| schema_crc in GetInfo | Finds a firmware/schema mismatch at connect | MAVLink `CRC_EXTRA` | No check |
| Code generator **last** | First prove the frame on hardware; write the first messages by hand | — | Generator first |

## Left out of v1 (room is kept)

| Feature | Why not now | Room kept by |
|---|---|---|
| Signing / encryption | TLS covers network links; USB/UART are local | reserved flag bits |
| Frame fragmentation | Offset-based messages carry big data | — |
| Multi-hop routing | No need yet | src/dst addresses |
| Pipelined requests | Stop-and-wait is enough | reply cache can grow per txn |
