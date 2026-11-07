# haolink frame (version 1)

Author: Hao Tran · Status: 🟡 draft, frozen once reviewed

The frame is the part that **never changes**. Everything new goes into messages
(`core-messages.md`), using the growth rules in `evolution.md`.

```
 0      2     3      4        6        8      10    11    12      13         16       16+N
 ┌──────┬─────┬──────┬────────┬────────┬──────┬─────┬─────┬───────┬──────────┬────────┬────────┐
 │A5 5A │ ver │flags │ length │ msg_id │ txn  │ dst │ src │status │ reserved │payload │ CRC-32 │
 │magic │  1  │      │  u16   │  u16   │ u16  │ u8  │ u8  │  u8   │ 3 × 0x00 │ N bytes│  u32   │
 └──────┴─────┴──────┴────────┴────────┴──────┴─────┴─────┴───────┴──────────┴────────┴────────┘
 └──────────────────────── header: 16 bytes ─────────────────────────────────┘
                └──────────────────────── covered by the CRC ──────────────────────────┘
```

All numbers are **little-endian**. Frame size = 16 + N + 4 bytes (20 to 65 555).

## Header fields

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 2 | magic | Always `A5 5A` on the wire (byte 0 = `0xA5`) |
| 2 | 1 | version | `1`. Changes only if the frame itself changes |
| 3 | 1 | flags | kind + options, see below |
| 4 | 2 | length | Payload bytes N (0 to 65 535). Does not count header or CRC |
| 6 | 2 | msg_id | Which message; ranges in `core-messages.md` |
| 8 | 2 | txn | Request: id chosen by the sender. Response: copied from the request. Event: the device's event counter |
| 10 | 1 | dst | Receiver address |
| 11 | 1 | src | Sender address |
| 12 | 1 | status | `0` in requests and events; result code in responses |
| 13 | 3 | reserved | Must be `00 00 00` |
| 16 | N | payload | Message fields, see `core-messages.md` |
| 16+N | 4 | crc | CRC-32 over bytes 2 .. 15+N |

### flags

| Bit | Name | Meaning |
|---|---|---|
| 0-1 | kind | `0` request · `1` response · `2` event · `3` not used (frame is dropped) |
| 2 | no_reply | Request only: run it, send no response (also none on error) |
| 3-7 | reserved | Must be 0 |

### Addresses

| Value | Who |
|---|---|
| `0x00` | Host (PC tool) |
| `0x01`-`0xFE` | Devices. A device with one link uses `0x01` |
| `0xFF` | Broadcast: every device runs it, **no device replies**. Only messages marked "broadcast OK" |

A device ignores frames whose `dst` is not its own address or `0xFF`. A response goes back to the
request's `src`. Events go to `0x00`.

### status (responses)

| Code | Name | Meaning |
|---|---|---|
| 0 | ok | Done |
| 1 | unknown_msg | The device has no such msg_id |
| 2 | bad_length | Payload shorter than the message needs |
| 3 | bad_param | A field value is out of range or unknown |
| 4 | busy | Try again later |
| 5 | not_ready | The device is not in a state to do this (not homed, not set up) |
| 6 | not_allowed | Refused for safety (motion off, interlock open) |
| 7 | failed | Tried and failed |
| 8 | unsupported | The device lacks this feature, flag or value |
| 9 | accepted | Long job started; a `JobDone` event comes later |
| 10-63 | (reserved) | Future common codes |
| 64-255 | project | Defined by each project |

When the status is not `ok` or `accepted`, the payload is empty, unless the message defines an error payload.

## CRC

CRC-32/ISO-HDLC, the one used by zlib, Ethernet and PNG:

| Parameter | Value |
|---|---|
| Polynomial | `0x04C11DB7` (reflected: `0xEDB88320`) |
| Init / final XOR | `0xFFFFFFFF` / `0xFFFFFFFF` |
| Reflect in / out | yes / yes |
| Check value | CRC of ASCII `123456789` = `0xCBF43926` |
| Covers | bytes 2 .. 15+N (everything except the magic) |
| On the wire | little-endian u32 |

PC: `zlib.crc32(frame[2:16+N])`. MCU: a 1 KB table, or hardware CRC where it has bit reversal
(STM32 F0/F3/F7/G4/H7, ⚪ check each part's reference manual; F1/F4 lack it, so use the table).

## Worked example

Ping request from the host (`0x00`) to device `0x01`, txn 1, payload `"hi"`:

```
a5 5a | 01 | 00 | 02 00 | 01 00 | 01 00 | 01 | 00 | 00 | 00 00 00 | 68 69 | f5 01 3a 82
magic  ver  req  len=2   Ping    txn=1   dst  src  st   reserved    "hi"    CRC
```

Its response (kind 1, dst/src swapped, same txn and msg_id):

```
a5 5a 01 01 02 00 01 00 01 00 00 01 00 00 00 00 68 69 37 d1 1c 51
```

## Receiving (parser rules)

```
 HUNT ──A5 5A──► HEADER (14 more bytes) ──checks ok──► BODY (N + 4 bytes) ──CRC ok──► FRAME
  ▲                        │ bad                              │ CRC bad
  └──── rescan from the byte after the failed A5 ◄────────────┘
```

| Step | Rule |
|---|---|
| 1 | Look for `A5 5A` |
| 2 | Header checks: version = 1, kind ≠ 3, length ≤ this side's max_payload. If one fails: not a frame, rescan |
| 3 | Read payload + CRC. If the CRC is wrong: drop the frame, count `rx_crc_errors`, rescan |
| 4 | Rescan starts at the byte **after** the failed `A5`, using the bytes already received, so a real frame hidden inside junk is not lost |
| 5 | Byte timeout: a started frame with no new byte for 100 ms (set per transport) is dropped |
| 6 | Good CRC but a reserved bit or byte is not 0: a request gets status `unsupported`; anything else is dropped and counted |

## Request and response rules

| Rule | Detail |
|---|---|
| One at a time | A host keeps at most **one** open request per device (stop-and-wait). Events can arrive at any time |
| Response | Same msg_id and txn as the request; dst = request src; src = this device |
| New request | The host adds 1 to txn for each new request (wraps 0xFFFF → 0) |
| Retry | No response within the timeout (default 500 ms) → resend the **same bytes** (same txn), up to 2 times |
| Reply cache | The device keeps its last response per source address. A request with the same (src, txn, msg_id) gets the cached response and **is not run again**, so a retried "start" never starts twice |
| Exception | `StopAll` always runs, even when it matches the cache |
| Long jobs | Reply `accepted` at once, send `JobDone` when finished. Never hold a response for seconds |

## Events

Kind 2, sent by a device without a request, to `0x00`. `txn` is the device's event counter: +1 per event,
starting at 0 after boot. The host sees a gap → events were lost; a drop back to 0 together with a
`Boot` event → the device restarted. A device that cannot send an event (queue full) counts it in
`dropped_events`.

## Transports

| Kind | Examples | Note |
|---|---|---|
| Byte stream | UART, RS-485, USB CDC, TCP | Parser rules above |
| Packet | USB bulk, UDP, MQTT, BLE | One packet may hold one or more whole frames, or part of one; the same parser handles both |
| USB bulk | | A frame whose size is an exact multiple of the endpoint size (64 B) is followed by a zero-length packet |

Every device accepts a payload of at least **128 bytes**; it reports its real limit in `GetInfo`.
