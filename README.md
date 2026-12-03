# HaoLink

A small, strict packet protocol between a microcontroller and a PC (or between boards), over UART,
RS-485, USB, TCP or MQTT. One frozen frame, a set of core messages every device has, and clear rules
for adding more without breaking old boards or tools.

Author: Hao Tran · License: Apache-2.0

**Status:** 🟡 spec draft 0.6. C board library and Rust PC tool written; they pass every vector and talk to each other
end to end (also through damaged bytes, BLE-sized pieces and RS-485 turns). Fuzzed, cross-checked C against
Rust, exchange rules model-checked. ⚪ Nothing bench-checked on hardware yet. Plan: [docs/roadmap.md](docs/roadmap.md).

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
| Many boards on one link | src / dst addresses, broadcast; on RS-485 a board speaks only in its turn |
| Several hosts at once | PC on USB + phone on BLE: one host slot and one watchdog each |
| Bluetooth LE, WiFi | BLE service defined; devices found by BLE scan or DNS-SD |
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
| [docs/roadmap.md](docs/roadmap.md) | Vision, phases, lessons from other protocols, risks |
| [spec/model/](spec/model/) | TLA+ model of the retry and reply-cache rules |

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
c/         the board library: C99, no malloc, no HAL (frame, receiver, device); tests in c/tests, fuzzing in c/fuzz
host/      the PC tool `haolink` and host library in Rust (written from the spec, not from c/);
           host/ui: the desktop UI `haolink-ui` (egui)
ports/     linux: fake device over TCP (damaged bytes, link profiles: RS-485 turns, BLE pieces, delay)
vectors/   the test contract every library must pass: CRC, frames, receiver streams, payloads (JSON)
tools/     haolink_gen.py (schema → spec tables, C header, Wireshark plugin), make_vectors.py, vectors_to_c.py,
           model_exchange.py, check_all.sh (every check), spec_to_docx.py; wireshark/haolink.lua (generated)
examples/  demo_project: a project schema to copy
docs/      design decisions, roadmap
planned:   ports/esp32_idf (ESP32-S3, ESP32), ports/stm32_hal, Android library
```

After editing `schema/core.toml`: `python3 tools/haolink_gen.py`, then
`python3 -m unittest discover -s tools`.

## Try it without a board

```sh
make -C ports/linux && ./ports/linux/build/fake_device &          # fake device on 127.0.0.1:7720
cd host && cargo run --release -- --tcp 127.0.0.1:7720 info       # also: ping, stats, param-get,
cargo run --release -- --tcp 127.0.0.1:7720 conformance           #   param-set, upgrade, listen, stop
cargo run --release -p haolink-ui                                 # the same in a window
```

The window (`host/ui`): a status bar that says plainly whether the link, the board and the watchdog are
fine; a red **STOP** that is always in the same place (key: Esc, even while typing); screens for the
board, parameters, events and raw messages; Ctrl+K searches every command.

`HAOLINK_TRACE=1` prints every frame the tool sends and receives.

## See the bytes in Wireshark

```sh
cd host && cargo run --release -- --serial /dev/ttyUSB0:115200 capture bus.pcap 60   # sends nothing
wireshark -X lua_script:tools/wireshark/haolink.lua bus.pcap
```

Every message and field shows by name; a wrong CRC is marked. TCP port 7720 is decoded live.

## Check everything

```sh
tools/check_all.sh          # schema, vectors, model, C tests, fuzz replay, Rust tests, cross-check (~1 min)
tools/check_all.sh --long   # plus 10 min fuzzing per target (CI runs it every night)
```
