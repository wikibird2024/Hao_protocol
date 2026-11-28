# HaoLink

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
| [spec/overview.md](spec/overview.md) | Start here: what it is, terms, how it works, conformance, security |
| [spec/frame.md](spec/frame.md) | The frame: bytes, CRC, parser rules, request/response rules |
| [spec/core-messages.md](spec/core-messages.md) | Messages every device has: Ping, GetInfo, Heartbeat, Upgrade… |
| [spec/evolution.md](spec/evolution.md) | How to add messages and fields safely |
| [spec/schema-format.md](spec/schema-format.md) | The TOML schema: how to define messages (also for your own project) |
| [schema/core.toml](schema/core.toml) | The core messages as data: ids, fields, codes |
| [spec/open-issues.md](spec/open-issues.md) | Proposed changes, not decided yet |
| [docs/decisions.md](docs/decisions.md) | Why each choice, and what was turned down |

Whole spec as one Word/Google Docs file: `python3 tools/spec_to_docx.py` → `build/` (needs python3-markdown + LibreOffice).

## Use it in your own project

```
my-project/
├─ third_party/haolink/    git submodule, pinned to a HaoLink tag
└─ haolink/my_project.toml your messages, ids 0x1000-0xFFFF (example: examples/demo_project/demo.toml)

python3 third_party/haolink/tools/haolink_gen.py haolink/my_project.toml --out generated/
   → generated/my_project_messages.h   ids, codes, offsets for C
   → generated/my_project_messages.md  readable message reference
```

Add `--base <old>.toml` to check that a change keeps old boards and tools working (Part 3 rules).
Python programs can read the `.toml` directly with `tomllib` (Python 3.11+).

## Repo layout

```
spec/      the contract: frame, core messages, growth rules, schema format (Markdown)
schema/    core.toml: core ids, fields and codes; the single source for the tables in spec/
c/         haolink_core_messages.h (generated); the device library comes later: C99, no malloc, no HAL
vectors/   the test contract every library must pass: CRC, frames, receiver streams, payloads (JSON)
tools/     haolink_gen.py (schema → spec tables, C header), make_vectors.py, spec_to_docx.py
examples/  demo_project: a project schema to copy
docs/      design decisions
planned:   python/ (host library), ports/ (linux_serial, stm32_hal)
```

After editing `schema/core.toml`: `python3 tools/haolink_gen.py`, then
`python3 -m unittest discover -s tools`.
