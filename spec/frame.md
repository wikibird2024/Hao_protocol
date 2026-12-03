# HaoLink Specification — Part 1: Frame

| Document | HLS-1 Frame |
|---|---|
| Protocol version | 1 |
| Document version | 0.6 (draft) |
| Date | 2026-11-28 |
| Author | Hao Tran |
| Status | 🟡 Draft. Frozen at 1.0: after that, the frame changes only with a new protocol version |

Conventions and terms: Part 0 §3-§4.

## 1. Scope

This part defines the bytes of a frame, how a receiver finds and checks frames, and the rules for
requests, responses and events. Message contents are in Part 2.

## 2. Frame layout

```
 0      2     3      4        6        8      10    11    12      13         16       16+N
 ┌──────┬─────┬──────┬────────┬────────┬──────┬─────┬─────┬───────┬──────────┬────────┬────────┐
 │A5 5A │ ver │flags │ length │ msg_id │ txn  │ dst │ src │status │ reserved │payload │ CRC-32 │
 │magic │ u8  │  u8  │  u16   │  u16   │ u16  │ u8  │ u8  │  u8   │ 3 × 0x00 │ N bytes│  u32   │
 └──────┴─────┴──────┴────────┴────────┴──────┴─────┴─────┴───────┴──────────┴────────┴────────┘
 └──────────────────────── header: 16 bytes ─────────────────────────────────┘
                └──────────────────────── covered by the CRC ──────────────────────────┘
```

A frame is 16 + N + 4 bytes long (20 to 65 555), where N is the payload length.

## 3. Header fields

| Offset | Size | Field | Rule |
|---|---|---|---|
| 0 | 2 | magic | MUST be `A5 5A` (byte 0 = `0xA5`) |
| 2 | 1 | version | MUST be `1` for this version |
| 3 | 1 | flags | See §4 |
| 4 | 2 | length | Payload size N, 0 to 65 535. Header and CRC not counted |
| 6 | 2 | msg_id | Message id (Part 2 §2). `0x0000` MUST NOT be sent |
| 8 | 2 | txn | Request: chosen by the sender (§9.2). Response: copied from the request. Event: the event counter (§10) |
| 10 | 1 | dst | Receiver address (§5) |
| 11 | 1 | src | Sender address (§5) |
| 12 | 1 | status | MUST be `0` in requests and events. In responses: the result (§6) |
| 13 | 3 | reserved | MUST be sent as `00 00 00` |
| 16 | N | payload | Message data (Part 2) |
| 16+N | 4 | crc | CRC-32 (§7) |

## 4. Flags

| Bits | Name | Values |
|---|---|---|
| 0-1 | kind | `0` request · `1` response · `2` event · `3` not used (MUST NOT be sent) |
| 2 | no_reply | Requests only. `1`: the device runs the request and MUST NOT send a response, not even an error. MUST be `0` in responses and events |
| 3 | signed | Kept for message signing (Annex B), planned for document version 1.1. Until then it is a reserved bit: MUST be sent as `0`. No other feature may use it |
| 4-7 | reserved | MUST be sent as `0` |

## 5. Addressing

| Address | Meaning |
|---|---|
| `0x00` | Host. The address of the only host on a link |
| `0x01`-`0xDF` | Devices. A device alone on its link SHOULD use `0x01` |
| `0xE0`-`0xFE` | More hosts, when several hosts share one link (§5.1) |
| `0xFF` | Broadcast |

`0x00` and `0xE0`-`0xFE` are the **host addresses**.

1. A device MUST ignore a frame whose `dst` is neither its own address nor `0xFF`.
2. A device MUST NOT respond to a broadcast request.
3. A device MUST ignore a broadcast request for a message that Part 2 does not mark "broadcast OK".
4. A response MUST be sent to the request's `src`, with the device's own address as `src`.
5. Events MUST be sent to `0x00`, which here means "every host".
6. A device MUST NOT send with `src` = `0xFF`, and MUST NOT use a host address as its own.
7. A device MUST ignore a request whose `src` is not a host address. Exception: `StopAll` still runs
   (§8.2 rule 7), without a response.
8. A host MUST ignore a response whose `dst` is not its own address, and MUST accept events (`dst` =
   `0x00`) whatever its own address.

### 5.1 Links and hosts
A **link** is one way into a device: a UART, a USB port, one BLE connection, one TCP connection, one
MQTT session. A device MAY have several links open at the same time (for example USB and BLE).

1. A device knows a host by its **link and `src`** together. The same `src` on two links is two hosts.
2. A response MUST be sent on the link its request came in on.
3. A host alone on its link MUST use `0x00`. When several hosts share one link (an MQTT broker, an RS-485
   bus with two masters), each MUST use its own host address; one of them MAY use `0x00`.
4. A device sends each event on every open link (§10 rule 6).
5. Informative: the same idea as MAVLink routing, where a system remembers on which link it saw each
   sender and answers there; and ground stations take ids from the top of the range, devices from 1.

## 6. Status codes

<!-- haolink:enum status -->

| Code | Name | Meaning |
|---|---|---|
| 0 | ok | Done |
| 1 | unknown_msg | The device has no such `msg_id` |
| 2 | bad_length | Payload shorter than the message needs |
| 3 | bad_param | A field value is out of range or unknown |
| 4 | busy | Temporarily unable; the host MAY try again later |
| 5 | not_ready | Wrong state for this request (not homed, not set up) |
| 6 | not_allowed | Refused for safety (motion disabled, interlock open) |
| 7 | failed | Tried and failed |
| 8 | unsupported | Feature, flag, reserved bit or value not supported |
| 9 | accepted | Long job started; a `JobDone` event follows (§9.5) |
| 10-63 | (reserved) | For future common codes; MUST NOT be used by projects |
| 64-255 | project | Defined per project |

<!-- /haolink -->

When the status is neither `ok` nor `accepted`, the payload MUST be empty unless the message defines an
error payload.

## 7. Integrity: CRC-32

| Parameter | Value |
|---|---|
| Algorithm | CRC-32/ISO-HDLC (as used by zlib, Ethernet, PNG) |
| Polynomial | `0x04C11DB7` (reflected form `0xEDB88320`) |
| Initial value / final XOR | `0xFFFFFFFF` / `0xFFFFFFFF` |
| Reflect input / output | yes / yes |
| Check value | CRC of the ASCII text `123456789` = `0xCBF43926` |
| Covered bytes | Offset 2 to 15+N: everything except the magic |
| Byte order | Little-endian u32 |

Informative: on a PC, `zlib.crc32(frame[2:16+N])`. On a microcontroller, a 1 KB lookup table, or a
hardware CRC unit that supports bit reversal (⚪ check each chip's reference manual).

## 8. Receiving

### 8.1 States
```
 HUNT ──A5 5A──► HEADER (14 more bytes) ──§8.2 ok──► BODY (N + 4 bytes) ──CRC ok──► FRAME
  ▲                        │ fail                             │ CRC wrong
  └──── rescan from the byte after the failed A5 ◄────────────┘
```

### 8.2 Rules
1. The receiver MUST search for `A5 5A`.
2. After the 16 header bytes it MUST check: version = 1, kind ≠ 3, length ≤ its own `max_payload`.
   If a check fails, the bytes are not a frame.
3. It MUST then read N + 4 more bytes and check the CRC (§7).
4. On a failed check or a wrong CRC, the receiver MUST rescan starting at the byte after the failed
   `A5`, using bytes it has already received. A real frame inside junk is then not lost.
5. If a started frame gets no new byte for the byte timeout, the receiver MUST drop it. Default byte
   timeout: 100 ms; a transport binding MAY set another value.
6. A frame with a correct CRC but a non-zero reserved bit or byte (§3, §4) is handled per §8.3.
7. Safety first: a `StopAll` request with a correct CRC addressed to this device or to `0xFF` MUST
   run, whatever its reserved bits, flags or payload (Part 2 §5.6).

### 8.3 Error handling

| Condition | Receiver action | Counter (Part 2 §5.4) |
|---|---|---|
| Byte outside a frame | Skip | — |
| version ≠ 1, kind = 3, or length > max_payload | Not a frame; rescan | `rx_bad_frames` |
| Byte timeout inside a frame | Drop the partial frame | `rx_bad_frames` |
| CRC wrong | Drop; rescan | `rx_crc_errors` |
| Receive buffer full | Drop bytes | `rx_overflows` |
| `dst` not this device and not `0xFF` | Ignore | — |
| Request whose `src` is not a host address (§5 rule 7) | Ignore; a `StopAll` still runs, without a response | `rx_bad_frames` |
| Request from a new host while every host slot holds an armed watchdog or a running job (§9.4) | Respond `busy` (unless no_reply or broadcast); a `StopAll` still runs | — |
| Reserved bit or byte set, in a request | Respond `unsupported` (unless no_reply or broadcast) | `rx_bad_frames` |
| Reserved bit or byte set, in a response or event | Drop | `rx_bad_frames` |
| Unknown `msg_id` in a request | Respond `unknown_msg` | — |
| Payload too short for the message | Respond `bad_length` | — |
| Broadcast request for a non-broadcast message | Ignore | — |
| Host: response with no matching open request | Drop | — |
| Host: response whose `dst` is not its own address | Ignore | — |

## 9. Exchange rules

### 9.1 Stop-and-wait
A host MUST have at most one open request per device. A request is open until its response arrives,
or until its last retry times out. Events may arrive at any time.

### 9.2 Transaction ids
1. At the start of every connection (program start, port opened), the host MUST pick a **random**
   starting `txn`. A restarted host then does not repeat the `txn` values of its last run.
2. For every new request, the host MUST use the previous `txn` + 1 (wrapping from `0xFFFF` to `0x0000`).
3. A response MUST carry the request's `msg_id` and `txn`.
4. The host MUST match a response by (`src`, `txn`, `msg_id`).

### 9.3 Timeouts and retries
1. The response timeout and the retry count are set by the transport binding (§11.1). Defaults: 500 ms,
   2 retries.
2. On timeout, the host MAY resend the **identical** frame (same `txn`), up to the retry count.
3. A retry MUST NOT change any byte of the frame.
4. All retries MUST be sent within the reply-cache lifetime (§9.4) of the first send. Work that needs
   longer MUST use a long job (§9.5).
5. Before each retry, the host SHOULD give up any partial frame its receiver holds, as after a failed
   check (§8.2 rule 4): the bytes after its first `A5` are scanned again, so no whole frame is lost.
6. Before its last retry, the host SHOULD send nothing for one byte timeout (§11.1) while it keeps
   reading. A damaged `length` can make the device's receiver wait for up to `max_payload` + 20 bytes
   (§12 rule 1); small retries alone may never fill that, but the silence lets the device's byte
   timeout drop the partial frame. A response that arrives meanwhile still counts.
7. Informative: the same idea as the silent gap between Modbus RTU frames. HaoLink has no byte stuffing
   (see `docs/decisions.md`), so silence is what ends a frame whose length was damaged.

### 9.4 Reply cache and host slots
A device keeps one **host slot** for each host it serves (a link and `src`, §5.1). Each slot holds the
host's link watchdog (Part 2 §5.3) and two cache entries:

| Entry | Holds | Lifetime |
|---|---|---|
| Last response | The last response sent to that source for a **repeat-unsafe** request (Part 2 §4) | The reply-cache lifetime after it was sent (§11.1; default 2 s) |
| Last job | The request key of the last job answered `accepted`, and its current result (§9.5) | Until the next job from that source replaces it, or 60 s after the job ended |

1. A request whose (`src`, `txn`, `msg_id`) matches a live "last job" entry, or a repeat-unsafe request
   that matches a live "last response" entry, MUST NOT run again. The device MUST answer from the
   entry: the cached response, or the job's current result (§9.5).
2. A repeat-safe request (Part 2 §4) is not kept in "last response": a retry simply runs again.
3. An expired entry MUST NOT match. A request with an old key after expiry is a new request.
4. Exception: `StopAll` (Part 2 §5.6) MUST always run.
5. Requests with no_reply set and broadcast requests are not cached.
6. A device MUST have at least 2 host slots. A request from a host without a slot takes a free slot;
   if none is free, the slot used least recently that has no armed watchdog and no running job (§9.5)
   is cleared and reused. If every slot has one of them, the request is answered `busy` (and not run);
   a `StopAll` still runs.
7. When a link closes, the device clears that link's slots that have no armed watchdog and no running
   job. A slot with an armed watchdog stays until its watchdog runs out (Part 2 §5.3), so a host that
   disconnects while it controls the device still stops it.

### 9.5 Long jobs
1. A request that takes longer than the response timeout SHOULD be answered at once with `accepted`.
   A device MUST NOT hold back a response for longer than the timeout.
2. When the job ends, the device MUST store the final status and result in the "last job" entry
   (§9.4), then send a `JobDone` event (Part 2 §7.3).
3. Events are not acknowledged, so `JobDone` can be lost. A host that has not received `JobDone`
   within the job's expected time SHOULD resend the **identical** request. The device answers from the
   "last job" entry: `accepted` while the job runs, or the final status and result, as a normal response.
4. While a job runs, the device MUST keep serving other requests. A second job request from the same
   source, while one runs → `busy`.

## 10. Events

1. Events have kind 2, `status` = 0, `dst` = `0x00`.
2. `txn` is the device's event counter: it starts at 0 at boot and goes up by 1 for each event sent,
   wrapping from `0xFFFF` to `0x0000`.
3. A host that sees a gap in the counter knows events were lost. A counter back at 0 together with a
   `Boot` event means the device restarted.
4. An event that cannot be sent (send queue full) MUST be counted in `dropped_events`.
5. Events are not acknowledged.
6. A device MUST send each event on every open link (§5.1). A byte-stream link (UART, RS-485, USB CDC)
   is always open. A connection link is open while it is connected: TCP and MQTT from connect to
   disconnect, BLE from the moment the host turns on notifications (§11.3). The counter is one per
   device, so every link sees the same `txn` for the same event.
7. An event that could not be sent on one of the open links counts once in `dropped_events`.

## 11. Transport bindings

| Link | Rules |
|---|---|
| Byte streams: UART, RS-485, USB CDC, TCP | §8 as written |
| Packets: USB bulk, UDP, MQTT, BLE | A packet MAY hold one or more whole frames, or part of one; the receiver MUST run §8 over the packet bytes |
| BLE | §11.3 |
| USB bulk | A frame whose size is an exact multiple of the endpoint size MUST be followed by a zero-length packet |
| MQTT, UDP | One frame per message SHOULD be used |
| Shared half-duplex bus (RS-485 multi-drop) | Devices MUST NOT send on their own: a device sends its queued events only right after one of its own responses, while it holds the bus. The host gives each device a turn by polling it (for example a Heartbeat **without** no_reply) and waits until the bus is quiet before its next request |

### 11.1 Timing
The reply-cache lifetime MUST cover every retry (§9.3 rule 4):

```
reply_cache_lifetime ≥ (retries + 1) × response_timeout + byte_timeout
```

The `byte_timeout` term is the pause before the last retry (§9.3 rule 6).

| Link | Response timeout | Retries | Reply-cache lifetime | Byte timeout (§8.2 rule 5) |
|---|---|---|---|---|
| UART, RS-485, USB | 500 ms | 2 | 2 s | 100 ms |
| TCP, UDP, MQTT, BLE | 3 s | 2 | 10 s | 1 s |

1. A host and a device on the same link MUST use the same values: the row above, or project values
   that keep the formula true.
2. Informative: the same idea as CoAP's EXCHANGE_LIFETIME (RFC 7252 §4.8.2). The longer byte timeout
   lets a frame split over several BLE or network packets arrive in pieces.

### 11.2 One frame in one piece
1. A sender MUST write each frame in one piece: no other bytes (log text, another frame) between its
   first and last byte. In C: build the frame in one buffer, or hold one lock for the whole write.
2. A device SHOULD send log text as `Log` events (Part 2 §7.1) or on another port. Text written
   between whole frames is skipped by the receiver (§8.3) and does no harm.

### 11.3 Bluetooth Low Energy (BLE)

| Item | Value |
|---|---|
| Service UUID | `225239d8-03ef-4325-ab44-7e4e2b2862b3` |
| Characteristic UUID | `924f14b3-238a-48cb-9ac4-fbc7cd200c79` |
| Host → device | Write Without Response (Write also accepted) |
| Device → host | Notifications |
| Security | Encrypted link with authenticated pairing (LE Secure Connections) |

1. A device MUST offer one HaoLink service with this one characteristic, with the properties Write,
   Write Without Response and Notify.
2. The characteristic MUST require an encrypted link with authenticated pairing (LE Secure
   Connections); the device's BLE stack refuses access before that (Part 0 §9).
3. One BLE connection is one link (§5.1). It opens when the host turns on notifications and closes on
   disconnect.
4. A frame MAY be split over several writes or notifications, each at most ATT_MTU − 3 bytes. The
   receiver runs §8 over the bytes in order. The pieces of one frame MUST NOT be mixed with the pieces
   of another (§11.2).
5. The host SHOULD ask for an ATT_MTU of at least 247 bytes: fewer pieces per frame, faster upgrades.
6. The device SHOULD put the service UUID in its advertising data and its name in the scan response
   (§11.4).
7. Informative: the same shape as MCUmgr SMP over BLE (one characteristic, write + notify). HaoLink
   does not reuse the Nordic UART Service ids, so serial-over-BLE apps never take a HaoLink device for a
   plain serial port, and the other way round.

### 11.4 Finding devices

| Link | How the host finds devices |
|---|---|
| UART, USB CDC | Open the port, send `GetInfo` |
| RS-485 bus | `Ping` each device address in turn, one at a time, each with its response timeout |
| BLE | Scan for the service UUID (§11.3) |
| TCP, UDP on a local network | DNS-SD over mDNS (RFC 6762, RFC 6763): service `_haolink._tcp` or `_haolink._udp` |
| MQTT | Not defined yet (open issue OI-12) |

1. A DNS-SD record SHOULD carry these TXT keys: `v` = protocol version (`1`), `uid` = GetInfo `uid` as
   24 hex digits, `type` = `device_type` as 4 hex digits, `schema` = `schema_crc` as 8 hex digits. The
   port is in the SRV record and is chosen by the project.
2. What a host finds is only a hint. It MUST still start with `GetInfo` (Part 3 §6).
3. Informative: the service names are not registered with IANA yet. Register them (RFC 6335) before
   HaoLink devices are sold or published.

## 12. Limits

| Item | Value |
|---|---|
| Minimum `max_payload` every device MUST accept | 128 bytes |
| Largest possible payload | 65 535 bytes |
| A device's real limit | Reported in `GetInfo` (Part 2 §5.2) |

1. A receiver SHOULD keep its `max_payload` no larger than it needs. A damaged `length` field makes it
   wait for up to `max_payload` + 20 bytes before the CRC check finds the damage (§8.2), and steady
   traffic keeps the byte timeout from firing. A host SHOULD use the device's `max_payload` from
   `GetInfo` as its own limit for that device.

## Annex A (informative): worked example

Ping request from the host (`0x00`) to device `0x01`, `txn` 1, payload `"hi"`:

```
a5 5a | 01 | 00 | 02 00 | 01 00 | 01 00 | 01 | 00 | 00 | 00 00 00 | 68 69 | f5 01 3a 82
magic  ver  req  len=2   Ping    txn=1   dst  src  st   reserved    "hi"    CRC
```

Its response: kind 1, `dst` and `src` swapped, the same `txn` and `msg_id`:

```
a5 5a 01 01 02 00 01 00 01 00 00 01 00 00 00 00 68 69 37 d1 1c 51
```

## Annex B (informative): planned message signing

Planned for document version 1.1. Written down now so that flag bit 3 and the layout stay free for it.
The idea is MAVLink 2 message signing.

```
 header (flags bit 3 = 1) | payload ... | link_id | timestamp | signature | CRC-32
                          └──────── length N counts all of these ─────────┘
```

| Field | Size | Meaning |
|---|---|---|
| link_id | 1 | Sender's link number, so a frame copied to another link fails |
| timestamp | 6 | u48, 10 µs units, MUST go up for every frame from the same sender and link |
| signature | 6 | First 6 bytes of SHA-256(secret key ‖ bytes 2 to 15+N−6 of the frame) |

1. The trailer sits inside the payload, so the frame layout, the receiver (§8) and the CRC stay as they
   are. A 1.0 device sees a reserved bit set and answers `unsupported` (§8.3).
2. Left for 1.1: how the 32-byte secret key is set (MAVLink allows it only over USB), and which
   messages may stay unsigned. `StopAll` always runs, signed or not (§8.2 rule 7).

## Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.1 | 2026-11-07 | Hao Tran | First draft |
| 0.2 | 2026-11-07 | Hao Tran | Numbered sections, MUST/SHOULD rules, error-handling table, explicit host matching and retry rules |
| 0.3 | 2026-11-07 | Hao Tran | Review fixes: random starting txn and cache lifetime (stale cache skipped real commands); "last job" entry so a lost JobDone can be recovered; busy for a second job; StopAll runs whatever the reserved bits; rule for shared half-duplex buses |
| 0.4 | 2026-11-08 | Hao Tran | OI-1: timeout, retries and reply-cache lifetime per link, from one formula (§9.3, §11.1). OI-2: only repeat-unsafe responses are cached (§9.4). OI-4: each frame written in one piece (§11.2) |
| 0.6 | 2026-11-28 | Hao Tran | §9.3 rules 5-7 and the §11.1 formula: give up a partial frame before a retry, pause one byte timeout before the last retry (found by the damaged-bytes test). §12 rule 1: keep max_payload small. OI-5: host addresses `0xE0`-`0xFE`, links, a host is link + `src`, responses on the arrival link, events on every open link, host slots (§5, §5.1, §8.3, §9.4, §10). OI-6: watchdog per host slot (§9.4). OI-7: BLE binding (§11.3) and byte timeout per link (§11.1). OI-8: flag bit 3 kept for signing (§4, Annex B). OI-10: finding devices (§11.4). No frame byte changed |
