# HaoLink roadmap

Author: Hao Tran · Updated 2026-12-05

## Vision

HaoLink becomes a standard that other people can build devices and tools for without asking Hao: a
small frozen frame, clear rules, a test kit that says "conforming" or not, and tools that work on day
one. It may later belong to Hao's own company, so the spec, the code and the name must stay clean
(no company code, no other company's names or ids).

## How a result is proven (the loop)

```
 change ─► spec + decision row ─► vectors ─► C + Rust code
   ▲                                              │
   │   every push (CI): tools/check_all.sh        ▼
   │   schema, vectors, model, C tests, fuzz replay,
   │   Rust tests, C↔Rust cross-check, Wireshark plugin
   │                                              │
   └── bug found ◄── nightly: 10 min fuzzing per target
                 ◄── each release: conformance on every board (bench sheet)
```

## Phases

Each phase ends with a check, not a date.

| | Phase | Work | Done when |
|---|---|---|---|
| 🟢 | 0. Spec + both libraries | Spec 0.6, vectors, C board library, Rust PC tool, fake device | Every vector passes in C and Rust; end-to-end tests pass |
| 🟢 | 1. Lock | `tools/check_all.sh`, CI file; commit and push | CI green on GitHub (2026-12-04; a failed step shows as an annotation) |
| 🟢 | 2. Prove | Fuzzing (2 targets), C↔Rust cross-check, model of the exchange, link profiles | Zero crashes in long runs; model cases as expected |
| ⚪ | 3. Hardware | ESP32-S3 + ESP32: UART, USB, BLE, WiFi TCP; RS-485 with two boards | Bench sheet all 🟢 |
| 🟡 | 4. Tools | 🟢 Wireshark plugin, 🟢 capture (sniffer), 🟡 desktop UI (fake device only, ⚪ real board); ⚪ Android library, ⚪ logic-analyzer decoder (sigrok) | Each passes every vector |
| 🟡 | 5. Gaps | 🟢 RS-485 turns in C; open issues OI-12 to OI-19 | Each has a decision row |
| ⚪ | 6. Standard | Device levels, test kit, module id registry, spec website, 1.0 freeze | An outside developer passes the kit alone |

## Lessons taken from others

| Lesson from | What went wrong | HaoLink's answer |
|---|---|---|
| UAVCAN v0 → v1 (now DroneCAN / Cyphal) | A breaking change split the community | Frame frozen; growth rules (Part 3) |
| UAVCAN | Boot loaders already shipped kept the old protocol | OI-18: freeze a boot-loader set |
| UAVCAN | Tools lagged the new version | Tools generated from the schema (C header, Wireshark) |
| MAVLink 2 | Signed and unsigned devices mixed badly; key setup is hard | Layout fixed early (Annex B); OI-17 before 1.1 |
| MAVLink dialects | Two projects took the same id | Projects told apart by `schema_crc`; OI-19 registry |
| MAVLink C parser | Fuzzing found a security bug | Fuzzing from the start (`c/fuzz`) |
| Modbus | No authentication; old commands can be replayed | Wireless rules (Part 0 §9); signing with a timestamp (1.1) |
| Modbus user codes | The same code means different things | `schema_crc` in GetInfo |
| TLA+ at ZooKeeper | Unclear design text hid bugs | `spec/model/Exchange.tla`; found OI-13 |
| Emulators | Timing passes there, fails on a board | Logic on the PC; timing only on the bench (⚪ until then) |

## Risks

| | Risk | What to do |
|---|---|---|
| 🔴 | Ownership: the work is done on a shared company Claude account, and maybe in work hours or on company machines | Check the job contract (invention clause) before calling it your own; keep personal work on personal time and accounts. ⚪ not legal advice |
| 🟡 | The name: no exact "HaoLink" trademark found in a quick US search; "JÍ HAO LINK" is registered in class 9 (electronics) | Search Vietnam (IP Vietnam) and WIPO before using the name for a company. ⚪ |
| 🟡 | Growing too big (said of Cyphal v1) | Core stays small; everything else is a module or a profile |
| 🟡 | One person | The vectors, tests and decision log are what lets someone else carry on |

## Sources

- UAVCAN split: https://forum.opencyphal.org/t/uavcan-v1-is-now-cyphal/1622 ·
  https://forum.opencyphal.org/t/cyphal-vs-droneCAN/1814 · https://forum.opencyphal.org/t/uavcan-v1-0-and-ardupilot/671
- MAVLink: https://mavlink.io/en/guide/message_signing.html · https://mavlink.io/en/guide/mavlink_version.html ·
  https://mavlink.io/en/messages/dialects.html
- MAVLink fuzzing: https://auterion.com/improving-the-security-of-px4-by-fuzz-testing-the-mavlink-c-parser
- Modbus security: https://www.cyberbit.com/ot-security/scada-modbus-protocol-vulnerabilities/ ·
  https://www.cisa.gov/ics/advisories/ICSA-17-101-01
- Cyphal ids: https://deepwiki.com/OpenCyphal/public_regulated_data_types
- TLA+ case study: https://arxiv.org/pdf/2302.02703
- ESP32 emulation and bench tests: https://docs.espressif.com/projects/esp-idf/en/latest/esp32s3/api-guides/tools/qemu.html ·
  https://blog.golioth.io/golioth-hil-testing-part1/
- Name search: https://markinton.com/trademark/j-hao-link-97725568
