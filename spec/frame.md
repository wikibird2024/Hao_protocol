# HaoLink Specification — Part 1: Frame

| Document | HLS-1 Frame |
|---|---|
| Protocol version | 1 |
| Document version | 0.4 (draft) |
| Date | 2026-11-08 |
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
| 3-7 | reserved | MUST be sent as `0` |

## 5. Addressing

| Address | Meaning |
|---|---|
| `0x00` | Host |
| `0x01`-`0xFE` | Devices. A device alone on its link SHOULD use `0x01` |
| `0xFF` | Broadcast |

1. A device MUST ignore a frame whose `dst` is neither its own address nor `0xFF`.
2. A device MUST NOT respond to a broadcast request.
3. A device MUST ignore a broadcast request for a message that Part 2 does not mark "broadcast OK".
4. A response MUST be sent to the request's `src`, with the device's own address as `src`.
5. Events MUST be sent to `0x00`.
6. A device MUST NOT send with `src` = `0xFF`.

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
| Reserved bit or byte set, in a request | Respond `unsupported` (unless no_reply or broadcast) | `rx_bad_frames` |
| Reserved bit or byte set, in a response or event | Drop | `rx_bad_frames` |
| Unknown `msg_id` in a request | Respond `unknown_msg` | — |
| Payload too short for the message | Respond `bad_length` | — |
| Broadcast request for a non-broadcast message | Ignore | — |
| Host: response with no matching open request | Drop | — |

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

### 9.4 Reply cache
For each source address it serves, a device MUST keep two entries:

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

## 11. Transport bindings

| Link | Rules |
|---|---|
| Byte streams: UART, RS-485, USB CDC, TCP | §8 as written |
| Packets: USB bulk, UDP, MQTT, BLE | A packet MAY hold one or more whole frames, or part of one; the receiver MUST run §8 over the packet bytes |
| USB bulk | A frame whose size is an exact multiple of the endpoint size MUST be followed by a zero-length packet |
| MQTT, UDP | One frame per message SHOULD be used |
| Shared half-duplex bus (RS-485 multi-drop) | Devices MUST NOT send on their own: a device sends its queued events only right after one of its own responses, while it holds the bus. The host gives each device a turn by polling it (for example a Heartbeat **without** no_reply) and waits until the bus is quiet before its next request |

### 11.1 Timing
The reply-cache lifetime MUST cover every retry (§9.3 rule 4):

```
reply_cache_lifetime ≥ (retries + 1) × response_timeout
```

| Link | Response timeout | Retries | Reply-cache lifetime |
|---|---|---|---|
| UART, RS-485, USB | 500 ms | 2 | 2 s |
| TCP, UDP, MQTT, BLE | 3 s | 2 | 10 s |

1. A host and a device on the same link MUST use the same values: the row above, or project values
   that keep the formula true.
2. Informative: the same idea as CoAP's EXCHANGE_LIFETIME (RFC 7252 §4.8.2).

### 11.2 One frame in one piece
1. A sender MUST write each frame in one piece: no other bytes (log text, another frame) between its
   first and last byte. In C: build the frame in one buffer, or hold one lock for the whole write.
2. A device SHOULD send log text as `Log` events (Part 2 §7.1) or on another port. Text written
   between whole frames is skipped by the receiver (§8.3) and does no harm.

## 12. Limits

| Item | Value |
|---|---|
| Minimum `max_payload` every device MUST accept | 128 bytes |
| Largest possible payload | 65 535 bytes |
| A device's real limit | Reported in `GetInfo` (Part 2 §5.2) |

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

## Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.1 | 2026-11-07 | Hao Tran | First draft |
| 0.2 | 2026-11-07 | Hao Tran | Numbered sections, MUST/SHOULD rules, error-handling table, explicit host matching and retry rules |
| 0.3 | 2026-11-07 | Hao Tran | Review fixes: random starting txn and cache lifetime (stale cache skipped real commands); "last job" entry so a lost JobDone can be recovered; busy for a second job; StopAll runs whatever the reserved bits; rule for shared half-duplex buses |
| 0.4 | 2026-11-08 | Hao Tran | OI-1: timeout, retries and reply-cache lifetime per link, from one formula (§9.3, §11.1). OI-2: only repeat-unsafe responses are cached (§9.4). OI-4: each frame written in one piece (§11.2) |
