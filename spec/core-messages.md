# HaoLink Specification — Part 2: Core Messages

| Document | HLS-2 Core Messages |
|---|---|
| Protocol version | 1 |
| Document version | 0.6 (draft) |
| Date | 2026-11-28 |
| Author | Hao Tran |
| Status | 🟡 Draft |

Conventions and terms: Part 0 §3-§4. Frame rules: Part 1.

## 1. Scope

This part defines the message id ranges, the payload data types, and the core messages that every
HaoLink device shares. Messages are added and changed only as allowed by Part 3.

## 2. Message id ranges

| Range | Owner | Rule |
|---|---|---|
| `0x0000` | — | MUST NOT be used. Catches all-zero junk |
| `0x0001`-`0x00FF` | Core | Defined only in this part. Same meaning on every device |
| `0x0100`-`0x0FFF` | Shared modules | Reusable blocks (motor, IO, sensor, power…). Each module owns a block of 16 ids |
| `0x1000`-`0xFFFF` | Project | Defined by each project |

## 3. Data types

All payload fields are packed: no padding, no alignment, little-endian (Part 0 §3).

| Type | Size | Encoding |
|---|---|---|
| `u8` `u16` `u32` `u64` | 1 2 4 8 | Unsigned integer |
| `i8` `i16` `i32` `i64` | 1 2 4 8 | Two's complement integer |
| `f32` | 4 | IEEE 754 binary32 |
| `bool` | 1 | `0` false, `1` true. Other values MUST be treated as `bad_param` |
| `T[n]` | n × size(T) | Fixed array of n items |
| `str` | 1 + len | u8 length, then that many UTF-8 bytes; no terminating zero; at most 255 bytes |
| `bytes` | rest | All remaining payload bytes. Only allowed as the **last** field |

## 4. Message summary

**Required**: every conforming device MUST implement it (Part 0 §8). **Conditional**: MUST be
implemented when the condition holds. **Optional**: MAY be implemented; if not, the device answers
`unknown_msg`.

The ids, fields and codes in this part come from `schema/core.toml` (Part 4). The tables between
generated markers are written by `tools/haolink_gen.py`: change the schema, not the tables.

<!-- haolink:summary -->

| id | Name | Kind | Device support | Broadcast OK | Repeat-safe | § |
|---|---|---|---|---|---|---|
| `0x0001` | Ping | request | Required |  | ✔ | 5.1 |
| `0x0002` | GetInfo | request | Required |  | ✔ | 5.2 |
| `0x0003` | Heartbeat | request | Required | ✔ | ✔ | 5.3 |
| `0x0004` | GetStats | request | Required |  | ✔ | 5.4 |
| `0x0005` | Reset | request | Optional |  | ✔ | 5.5 |
| `0x0006` | StopAll | request | Required | ✔ | ✔ | 5.6 |
| `0x0010` | ParamGet | request | Optional |  | ✔ | 6.2 |
| `0x0011` | ParamSet | request | Conditional: if any parameter is writable |  | ✔ | 6.3 |
| `0x0020` | Log | event | Optional |  | — | 7.1 |
| `0x0021` | Fault | event | Required |  | — | 7.2 |
| `0x0022` | JobDone | event | Conditional: if any request can answer `accepted` |  | — | 7.3 |
| `0x0023` | Boot | event | Required |  | — | 7.4 |
| `0x0030` | UpgradeBegin | request | Optional, all four together |  | ✘ | 8.2 |
| `0x0031` | UpgradeWrite | request | Optional, all four together |  | ✔ | 8.3 |
| `0x0032` | UpgradeCommit | request | Optional, all four together |  | ✔ | 8.4 |
| `0x0033` | UpgradeAbort | request | Optional, all four together |  | ✔ | 8.5 |

<!-- /haolink -->

**Repeat-safe** (✔): running the request twice has the same effect as running it once, so a retry
simply runs again (Part 1 §9.4). A request marked ✘ is **repeat-unsafe**: its response is cached and a
retry is answered from the cache. Events: —. UpgradeBegin is ✘ because a second run erases the flash again. Every module and project message MUST state whether it is
repeat-safe; one that does not is repeat-unsafe. A message's mark MUST NOT change (Part 3 rule 2.9).

Ids kept free for later core messages: `0x0007`-`0x000F` device, `0x0012`-`0x001F` parameters,
`0x0024`-`0x002F` events, `0x0034`-`0x003F` upgrade, `0x0040`-`0x00FF` unassigned.

## 5. Device messages

### 5.1 Ping (`0x0001`)

<!-- haolink:message Ping -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | data | bytes | Any content, up to `max_payload` |

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | data | bytes | The request's bytes, unchanged |

<!-- /haolink -->

Used to check the link and measure round-trip time.

### 5.2 GetInfo (`0x0002`)

<!-- haolink:message GetInfo -->

**Request:** empty.

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | proto_version | u8 | Highest protocol version the device speaks: `1` |
| 1 | fw_major | u8 | Firmware version, major |
| 2 | fw_minor | u8 | Firmware version, minor |
| 3 | fw_patch | u8 | Firmware version, patch |
| 4 | max_payload | u16 | Largest payload the device accepts; MUST be ≥ 128 |
| 6 | device_type | u16 | Set by the project; `0` = not set |
| 8 | schema_crc | u32 | Schema check (Part 3 §4); `0` = not set |
| 12 | uid | u8[12] | Chip unique id, zero-padded when shorter |
| 24 | name | str | Board name, for people |

<!-- /haolink -->

A host SHOULD send GetInfo first after connecting.

### 5.3 Heartbeat (`0x0003`) · broadcast OK

<!-- haolink:message Heartbeat -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | timeout_ms | u16 | Watchdog time for the sending host; `0` disarms its watchdog |

**Response:** empty.

<!-- /haolink -->

1. Every host slot (Part 1 §9.4) has its own link watchdog. A Heartbeat acts only on the watchdog of
   the host that sent it (its link and `src`).
2. `timeout_ms` > 0 MUST arm that watchdog, or restart it if already armed.
3. `timeout_ms` = 0 MUST disarm it.
4. When any armed watchdog runs out, the device MUST do what StopAll does (§5.6), MUST send `Fault`
   with `link_lost` and the host's address as `detail` (§7.2), and MUST disarm that watchdog. The
   watchdogs of other hosts stay as they are.
5. A host that arms the watchdog SHOULD send Heartbeat at least three times per `timeout_ms`. It often
   sends it with no_reply.
6. A host MUST arm its watchdog first with a Heartbeat that gets a response (not broadcast, not
   no_reply). `busy` means no host slot was free (Part 1 §9.4 rule 6) and the watchdog is not armed.
7. A host that only watches (a monitor or logger) SHOULD NOT arm a watchdog.
8. Informative: ArduPilot's failsafe listens only to the ground station in control, so a second ground
   station cannot hide that the first one was lost. Here every host that arms counts on its own:
   losing any host that arms stops the device.

### 5.4 GetStats (`0x0004`)

The response holds seven counters, counted since boot, wrapping at 2³².

<!-- haolink:message GetStats -->

**Request:** empty.

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | uptime_ms | u32 | Milliseconds since boot |
| 4 | rx_frames | u32 | Good frames received |
| 8 | tx_frames | u32 | Frames sent |
| 12 | rx_crc_errors | u32 | Frames with a wrong CRC |
| 16 | rx_bad_frames | u32 | Frames rejected for any other reason (Part 1 §8.3) |
| 20 | rx_overflows | u32 | Bytes lost because the receive buffer was full |
| 24 | dropped_events | u32 | Events that could not be sent |

<!-- /haolink -->

### 5.5 Reset (`0x0005`)

<!-- haolink:message Reset -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | mode | u8 | What to restart: `0` application · `1` bootloader |

**Response:** empty.

<!-- /haolink -->

1. The device MUST send the response before it resets.
2. No bootloader → `unsupported`. Unsafe at this moment (for example motion running) → `not_allowed`.
3. After the restart the device sends `Boot` (§7.4).

### 5.6 StopAll (`0x0006`) · broadcast OK

<!-- haolink:message StopAll -->

**Request:** empty.

**Response:** empty.

<!-- /haolink -->

The response status is always `ok`.

1. The device MUST bring every output to its safe state (motion stopped, heaters and drivers off).
2. StopAll MUST NOT be refused, MUST always run (even when it matches the reply cache, Part 1 §9.4),
   MUST NOT block, and MUST be safe to repeat.
3. Safety wins over format rules: StopAll MUST run even when its reserved bits or bytes are not 0,
   or its payload is not empty (Part 1 §8.2 rule 7). The device ignores the payload and answers `ok`
   (no answer if no_reply or broadcast).

## 6. Parameters

A parameter is a setting with a `u16` id, defined by the project.

### 6.1 Type codes

<!-- haolink:enum param_type -->

| Code | Name | Meaning |
|---|---|---|
| 0 | u8 |  |
| 1 | i8 |  |
| 2 | u16 |  |
| 3 | i16 |  |
| 4 | u32 |  |
| 5 | i32 |  |
| 6 | u64 |  |
| 7 | i64 |  |
| 8 | f32 |  |
| 9 | bool |  |
| 10 | str | u8 length, then UTF-8 bytes (§3) |
| 11-255 | (reserved) |  |

<!-- /haolink -->

### 6.2 ParamGet (`0x0010`)

<!-- haolink:message ParamGet -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | param_id | u16 | Parameter id, defined by the project |

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | param_id | u16 | As in the request |
| 2 | type | u8 | Type code (§6.1) |
| 3 | value | bytes | Current value; size set by `type` |

<!-- /haolink -->

1. Unknown `param_id` → `bad_param`.
2. Write-only parameter → `not_allowed` (§6.4).

### 6.3 ParamSet (`0x0011`)

<!-- haolink:message ParamSet -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | param_id | u16 | Parameter id, defined by the project |
| 2 | type | u8 | Type code (§6.1) |
| 3 | value | bytes | New value; size set by `type` |

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | param_id | u16 | As in the request |
| 2 | type | u8 | Type code (§6.1) |
| 3 | value | bytes | Value now in use |

<!-- /haolink -->

1. Wrong `type` or out-of-range `value` → `bad_param`. The device MUST NOT clamp a value silently.
2. Read-only parameter → `not_allowed`.
3. Whether a value survives a reset is defined by the project.
4. A `str` value (type 10) is encoded as the `str` type of §3: a u8 length, then UTF-8 bytes. Too long
   for the parameter → `bad_param`.
5. Write-only parameter: the response carries `param_id` and `type` and an empty `value` (§6.4).

### 6.4 Write-only parameters

Secrets such as a WiFi password or a key are **write-only** parameters. Which parameters are
write-only is defined by the project.

1. ParamGet of a write-only parameter → `not_allowed`.
2. ParamSet of a write-only parameter answers with an empty `value`.
3. A device MUST NOT send the value of a write-only parameter in any message, `Log` text included.
4. A host SHOULD set write-only parameters only over a wired link or an encrypted one (Part 0 §9).
5. Informative: MAVLink extended parameters also carry strings (up to 128 bytes); write-only follows
   the BLE idea of a characteristic that can be written but not read.

## 7. Events

The frame's `txn` is the event counter (Part 1 §10); the payload holds only the event data.

### 7.1 Log (`0x0020`)

<!-- haolink:message Log -->

**Payload:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | level | u8 | `0` debug · `1` info · `2` warning · `3` error |
| 1 | text | bytes | UTF-8 text |

<!-- /haolink -->

### 7.2 Fault (`0x0021`)

<!-- haolink:message Fault -->

**Payload:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | fault_code | u16 | See the table below |
| 2 | is_active | bool | `1` fault raised, `0` fault cleared |
| 3 | detail | bytes | Optional, defined per `fault_code` |

<!-- /haolink -->

<!-- haolink:enum fault_code -->

| Code | Name | Meaning |
|---|---|---|
| `0x0000` | — | MUST NOT be used |
| `0x0001` | link_lost | A host's heartbeat watchdog ran out (§5.3); `detail`: the host address (u8) |
| `0x0002` | mcu_watchdog_reset | The chip's own watchdog reset it; sent after Boot |
| `0x0003`-`0x00FF` | — | Reserved for future core faults |
| `0x0100`-`0xFFFF` | project | Defined per project |

<!-- /haolink -->

### 7.3 JobDone (`0x0022`)

Sent when a request that was answered `accepted` (Part 1 §9.5) finishes.

<!-- haolink:message JobDone -->

**Payload:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | request_msg_id | u16 | `msg_id` of the request that started the job |
| 2 | request_txn | u16 | `txn` of that request |
| 4 | status | u8 | Final result (Part 1 §6) |
| 5 | result | bytes | Optional, defined by the request's message |

<!-- /haolink -->

JobDone is not acknowledged and can be lost. The host recovers by resending the original request
unchanged; the device answers from its "last job" entry (Part 1 §9.4, §9.5).

### 7.4 Boot (`0x0023`)

Sent once after every start-up, as the first event (event counter 0).

<!-- haolink:message Boot -->

**Payload:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | reset_reason | u8 | Why the device started: `0` power_on · `1` software · `2` watchdog · `3` brown_out · `4` reset_pin · `255` unknown |

<!-- /haolink -->

## 8. Firmware upgrade

### 8.1 Flow (informative)
```
host                                   device
 │ UpgradeBegin(size, crc)  ─────────►  checks size, erases (may answer accepted → JobDone)
 │ UpgradeWrite(0, chunk)   ─────────►  ◄── next_offset
 │ UpgradeWrite(off, chunk) ─────────►  ◄── next_offset   (a retry with the same offset is harmless)
 │ UpgradeCommit()          ─────────►  checks the CRC of the whole image → ok / failed
 │ Reset(0)                 ─────────►  boots the new image → Boot event
```

### 8.2 UpgradeBegin (`0x0030`)

<!-- haolink:message UpgradeBegin -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | image_size | u32 | Image size in bytes |
| 4 | image_crc | u32 | CRC-32 as in Part 1 §7, over the whole image |
| 8 | target | u8 | `0` = this device's main firmware; other values project-defined |

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | max_chunk | u16 | Largest `data` size for one UpgradeWrite |

<!-- /haolink -->

Image too large or unknown `target` → `bad_param`. Unsafe at this moment → `not_allowed`. A long erase
SHOULD answer `accepted` and then send `JobDone`. A new UpgradeBegin MUST drop any upgrade in progress.

### 8.3 UpgradeWrite (`0x0031`)

<!-- haolink:message UpgradeWrite -->

**Request:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | offset | u32 | Where `data` goes in the image |
| 4 | data | bytes | Image bytes |

**Response:**

| Offset | Field | Type | Meaning |
|---|---|---|---|
| 0 | next_offset | u32 | Bytes stored so far |

<!-- /haolink -->

1. `offset` MUST be ≤ `next_offset`: repeating a chunk is allowed; a gap → `bad_param`.
2. Writing past `image_size` → `bad_param`.
3. No upgrade in progress → `not_ready`.

### 8.4 UpgradeCommit (`0x0032`)

<!-- haolink:message UpgradeCommit -->

**Request:** empty.

**Response:** empty.

<!-- /haolink -->

When all `image_size` bytes are stored and their CRC equals `image_crc` → `ok`, and the new image MUST
be used from the next Reset. Otherwise → `failed`, and the old image MUST stay in use.

### 8.5 UpgradeAbort (`0x0033`)

<!-- haolink:message UpgradeAbort -->

**Request:** empty.

**Response:** empty.

<!-- /haolink -->

Drops the upgrade in progress; the old image stays in use.

## 9. Streaming data (informative)

One sample per frame wastes the link: every frame adds 20 bytes. A project event that streams samples
SHOULD send them in batches, with one time for the whole batch (the idea of SenML base time, RFC 8428):

| Field | Type | Meaning |
|---|---|---|
| t0_ms | u32 | Device uptime (as GetStats `uptime_ms`) when the first sample was taken |
| period_us | u32 | Time between two samples |
| samples | bytes | Samples packed back to back; count = size of `samples` / size of one sample |

| Payload | Example | Frame overhead |
|---|---|---|
| 16 B | one IMU sample | 56 % |
| 168 B | `t0_ms` + `period_us` + ten IMU samples | 11 % |
| 1 KB | firmware chunk | 2 % |

Lost batches show as a gap in the event counter (Part 1 §10).

## Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.1 | 2026-11-07 | Hao Tran | First draft |
| 0.2 | 2026-11-07 | Hao Tran | Numbered sections; Required/Conditional/Optional per message; fault-code table; `bool` validation; Boot is the first event; heartbeat send rate |
| 0.3 | 2026-11-07 | Hao Tran | Review fixes: StopAll runs whatever its reserved bits or payload; JobDone recovery by resending the request |
| 0.4 | 2026-11-08 | Hao Tran | OI-2: Repeat-safe column in §4. OI-3: streaming guideline (§9) |
| 0.5 | 2026-11-21 | Hao Tran | Ids, fields and codes moved to `schema/core.toml`; the §4 summary, field and code tables are generated from it. No wire change |
| 0.6 | 2026-11-28 | Hao Tran | OI-6: one watchdog per host slot; `link_lost` detail is the host address (§5.3, §7.2). OI-9: parameter type 10 `str`; write-only parameters (§6.1-§6.4) |
