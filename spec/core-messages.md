# haolink core messages (version 1)

Author: Hao Tran · Status: 🟡 draft

Every haolink device answers these messages. A device that lacks one (for example no upgrade)
replies `unknown_msg`. Payload byte order is little-endian, packed, no padding.

## Message id ranges

| Range | Owner | Rule |
|---|---|---|
| `0x0000` | (never used) | Catches all-zero junk |
| `0x0001`-`0x00FF` | Core (this file) | Same on every device, every project |
| `0x0100`-`0x0FFF` | Shared modules | Reusable blocks: motor, IO, sensor, power… One block of 16 ids per module |
| `0x1000`-`0xFFFF` | Project | Each project's own messages |

## Field types

| Type | Size | Note |
|---|---|---|
| `u8` `u16` `u32` `u64` | 1 2 4 8 | unsigned |
| `i8` `i16` `i32` `i64` | 1 2 4 8 | two's complement |
| `f32` | 4 | IEEE-754 |
| `bool` | 1 | `0` false, `1` true |
| `T[n]` | n × T | fixed array |
| `str` | 1 + len | u8 length, then UTF-8 bytes (max 255), no 0 at the end |
| `bytes` | rest | everything left in the payload; **last field only** |

## Overview

| id | Name | Kind | Broadcast OK |
|---|---|---|---|
| `0x0001` | Ping | request | |
| `0x0002` | GetInfo | request | |
| `0x0003` | Heartbeat | request | ✔ |
| `0x0004` | GetStats | request | |
| `0x0005` | Reset | request | |
| `0x0006` | StopAll | request | ✔ |
| `0x0010` | ParamGet | request | |
| `0x0011` | ParamSet | request | |
| `0x0020` | Log | event | |
| `0x0021` | Fault | event | |
| `0x0022` | JobDone | event | |
| `0x0023` | Boot | event | |
| `0x0030` | UpgradeBegin | request | |
| `0x0031` | UpgradeWrite | request | |
| `0x0032` | UpgradeCommit | request | |
| `0x0033` | UpgradeAbort | request | |

Free core ids are kept for later: `0x0007`-`0x000F` device, `0x0012`-`0x001F` params,
`0x0024`-`0x002F` events, `0x0034`-`0x003F` upgrade.

## Device messages

### 0x0001 Ping
Request: `data: bytes` (any, up to max_payload). Response: the same bytes, unchanged.
Used to test the link and measure round-trip time.

### 0x0002 GetInfo
Request: empty. Response:

| Offset | Field | Type | Note |
|---|---|---|---|
| 0 | proto_version | u8 | `1` |
| 1 | fw_major | u8 | |
| 2 | fw_minor | u8 | |
| 3 | fw_patch | u8 | |
| 4 | max_payload | u16 | Largest payload this device accepts (≥ 128) |
| 6 | device_type | u16 | Set by the project; `0` = not set |
| 8 | schema_crc | u32 | CRC-32 of the message schema; `0` = not set (see `evolution.md`) |
| 12 | uid | u8[12] | Chip unique id; zero-padded if shorter |
| 24 | name | str | Board name, for people |

### 0x0003 Heartbeat · broadcast OK
Request: `timeout_ms: u16`. Response: empty (often sent with `no_reply`).

| timeout_ms | Effect |
|---|---|
| `> 0` | Arms the link watchdog, or restarts it |
| `0` | Turns the watchdog off |

When the watchdog runs out, the device does what `StopAll` does, sends `Fault` (`link_lost`) and turns the
watchdog off. The watchdog is per device, not per sender.

### 0x0004 GetStats
Request: empty. Response: 7 × u32, counted since boot, wrapping at 2³²:

| Offset | Field | Counts |
|---|---|---|
| 0 | uptime_ms | time since boot |
| 4 | rx_frames | good frames received |
| 8 | tx_frames | frames sent |
| 12 | rx_crc_errors | frames with a wrong CRC |
| 16 | rx_bad_frames | wrong version, kind 3, too long, byte timeout, reserved bits set |
| 20 | rx_overflows | bytes lost because the receive buffer was full |
| 24 | dropped_events | events not sent (send queue full) |

### 0x0005 Reset
Request: `mode: u8` (`0` restart the app, `1` restart into the bootloader). The device sends the
response first, then resets. No bootloader → `unsupported`. Unsafe right now (motion running) → `not_allowed`.
After the reset, a `Boot` event follows.

### 0x0006 StopAll · broadcast OK
Request: empty. Response: empty, status `ok`.
Puts every output in a safe state (motion stops, heaters off…). Rules: it is **never refused**, it
**always runs** (even when it matches the reply cache), it does not block, and it is safe to repeat.

## Parameters

A parameter is a named setting with a u16 id, defined by the project.

| type code | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 |
|---|---|---|---|---|---|---|---|---|---|---|
| value type | u8 | i8 | u16 | i16 | u32 | i32 | u64 | i64 | f32 | bool |

### 0x0010 ParamGet
Request: `param_id: u16`. Response: `param_id: u16, type: u8, value: (type)`.
Unknown param_id → `bad_param`.

### 0x0011 ParamSet
Request: `param_id: u16, type: u8, value: (type)`. Response: the same three fields with the value now in
use. A wrong type or out-of-range value → `bad_param` (never clamped silently); read-only → `not_allowed`.
Whether a value survives a reset is up to the project.

## Events

The frame's `txn` is the event counter (see `frame.md`), so the payload holds only the event data.

### 0x0020 Log
`level: u8` (`0` debug, `1` info, `2` warning, `3` error), `text: bytes` (UTF-8).

### 0x0021 Fault
| Field | Type | Note |
|---|---|---|
| fault_code | u16 | `0x0001` link_lost (heartbeat watchdog) · `0x0002` mcu_watchdog_reset · `0x0003`-`0x00FF` reserved · `0x0100`+ project |
| is_active | bool | `1` fault raised, `0` fault cleared |
| detail | bytes | Optional, per fault_code |

### 0x0022 JobDone
Sent when a request that replied `accepted` finishes.

| Field | Type | Note |
|---|---|---|
| request_msg_id | u16 | msg_id of the request that started the job |
| request_txn | u16 | txn of that request |
| status | u8 | Final result, same codes as frame status |
| result | bytes | Optional, per message |

### 0x0023 Boot
Sent once after start-up. `reset_reason: u8`: `0` power-on · `1` software (Reset) · `2` watchdog ·
`3` brown-out · `4` reset pin · `255` unknown. The event counter starts again at 0.

## Firmware upgrade

```
host                                   device
 │ UpgradeBegin(size, crc)  ─────────►  checks size, erases (may reply accepted → JobDone)
 │ UpgradeWrite(0, chunk)   ─────────►  ◄── next_offset
 │ UpgradeWrite(off, chunk) ─────────►  ◄── next_offset   (retry = same offset, harmless)
 │ UpgradeCommit()          ─────────►  checks CRC of the whole image → ok / failed
 │ Reset(0)                 ─────────►  boots the new image → Boot event
```

### 0x0030 UpgradeBegin
Request: `image_size: u32, image_crc: u32` (CRC-32 as in `frame.md`, over the whole image), `target: u8`
(`0` = this device's main firmware; others are project-defined, e.g. a sub-board).
Response: `max_chunk: u16` (largest data size for one UpgradeWrite).
Image too big → `bad_param`. Unsafe now → `not_allowed`. Erase takes long → `accepted`, then `JobDone`.

### 0x0031 UpgradeWrite
Request: `offset: u32, data: bytes`. Response: `next_offset: u32` (bytes stored so far).
`offset` must be ≤ next_offset, so a repeated chunk is fine and a gap is refused (`bad_param`).
Write past image_size → `bad_param`. No UpgradeBegin before → `not_ready`.

### 0x0032 UpgradeCommit
Request: empty. Response: empty. All bytes written and the CRC matches → `ok`: the new image boots at the next
Reset. Otherwise → `failed`, and the old image stays.

### 0x0033 UpgradeAbort
Request: empty. Response: empty. Drops the upgrade; the old image stays.
