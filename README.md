# haolink

A small, strict packet protocol between a microcontroller and a PC (or between boards), over UART,
RS-485, USB, TCP or MQTT. One frozen frame, a set of core messages every device has, and clear rules
for adding more without breaking old boards or tools.

Author: Hao Tran · License: Apache-2.0

**Status:** 🟡 spec draft. Libraries not written yet. ⚪ Nothing bench-checked on hardware.

```
┌──────┬─────┬──────┬────────┬────────┬──────┬─────┬─────┬───────┬──────────┬─────────┬────────┐
│A5 5A │ ver │flags │ length │ msg_id │ txn  │ dst │ src │status │ reserved │ payload │ CRC-32 │
└──────┴─────┴──────┴────────┴────────┴──────┴─────┴─────┴───────┴──────────┴─────────┴────────┘
 └────────────────────────────── 16-byte header ─────────────────────────┘
```

## What you get

| Feature | How |
|---|---|
| Strong error check | CRC-32 (the one zlib uses) |
| Safe retries | txn id + cached reply: a repeated "start" never runs twice |
| Board pushes data | Events: Log, Fault, JobDone, Boot |
| Safety | StopAll (never refused), heartbeat watchdog → safe state |
| Many boards on one link | src / dst addresses, broadcast |
| Firmware upgrade | Offset-based chunks + whole-image CRC |
| Grows without breaking | Fields added at the end, ids never reused, reserved bits |

## Docs

| File | What |
|---|---|
| [spec/frame.md](spec/frame.md) | The frame: bytes, CRC, parser rules, request/response rules |
| [spec/core-messages.md](spec/core-messages.md) | Messages every device has: Ping, GetInfo, Heartbeat, Upgrade… |
| [spec/evolution.md](spec/evolution.md) | How to add messages and fields safely |
| [docs/decisions.md](docs/decisions.md) | Why each choice, and what was turned down |

## Repo layout (planned)

```
spec/      the contract (frame, core messages, growth rules)
docs/      design decisions
vectors/   golden frames every library must pass
tools/     make_vectors.py
python/    host library (uv project)
c/         device library: C99, no malloc, no HAL
ports/     linux_serial (demo device), stm32_hal
```
