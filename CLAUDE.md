# CLAUDE.md

Guidance for Claude Code in this repo.

## What this repo is

**HaoLink** (Hao Link Protocol, HLP): Hao Tran's personal packet protocol (MCU ↔ PC, board ↔ board). It is a personal project that goes
with Hao across jobs: **no company code, names, opcodes or headers, ever.** Author: Hao Tran.
License: Apache-2.0.

## Rules

- **The frame is frozen** (`spec/frame.md`). Changing it needs Hao's explicit OK and a new version number.
- **Growth rules** (`spec/evolution.md`): fields are only added at the end; ids, fields and codes are
  never reused; reserved bits stay 0.
- **`vectors/` is the contract.** Every library (C board library, Rust PC tools, later Android) must pass every vector. A behaviour
  change starts with a new vector. Vectors come from `tools/make_vectors.py`, which uses only stdlib +
  zlib and never the libraries it tests.
- **`schema/core.toml` is the single source** of message ids, fields, codes and flags (`spec/schema-format.md`).
  Edit the TOML, then run `tools/haolink_gen.py`. Never hand-edit text between `<!-- haolink:... -->`
  markers or `c/haolink_core_messages.h`. Behaviour rules (MUST/SHOULD) stay in the Markdown.
- **Spec first:** change the spec (Markdown + schema), then the vectors, then the code. A new decision gets
  a row in `docs/decisions.md`.
- **Safety:** StopAll is never refused and always runs; the heartbeat watchdog → safe state. Never weaken them.
- **C** (`c/`): C99, no malloc, no HAL, no OS. Style: `~/.claude/rules/c-code-style.md`: public functions
  `HaoLink_Verb()`, everything else snake_case, macros and enum values `HAO_LINK_`. Message ids:
  `HAO_LINK_MSG_<NAME>`. Builds with `-std=c99 -Wall -Wextra -Wpedantic -Werror`.
- **Rust** (`host/`): the PC tools (cargo). Written from the spec, never calling the C library, so the two
  check each other (`docs/decisions.md`). No Python library.
- **Ports** (`ports/`) compile against public vendor code only (ST's public HAL/CMSIS repos, Espressif's ESP-IDF),
  never a company project's headers. `ports/linux` is the fake device for host-side tests.
- Hardware-only behaviour: mark it ⚪ until it has been checked on a real board.

## Build and test (as phases land)

```sh
python3 tools/haolink_gen.py           # schema/core.toml → spec tables + c/haolink_core_messages.h
python3 tools/haolink_gen.py --check   # fails if anything generated is stale
python3 -m unittest discover -s tools  # schema tool tests (stdlib only)
python3 tools/spec_to_docx.py          # whole spec as one .docx (+ import into Google Docs) → build/
python3 tools/make_vectors.py          # regenerate vectors/ (must be byte-identical when nothing changed)
python3 tools/make_vectors.py --check  # fails if vectors/ is stale
make -C c/tests                        # C library: all vectors + device behaviour, with sanitizers
make -C ports/linux                    # fake device on Linux (TCP), for the PC tools
cd host && cargo test --workspace      # Rust PC tools + UI: all vectors + end-to-end against the fake device
cd host && cargo run --release -p haolink-ui   # desktop UI (host/ui): connect, params, events, STOP
make -C c/fuzz                         # fuzz the C library (clang); FUZZ_SECONDS=600 for a long run
python3 tools/model_exchange.py        # model check of the retry / reply-cache rules (spec/model/Exchange.tla)
tools/check_all.sh                     # every check above in one command (CI runs it); --long adds fuzzing
```

Plan and risks: `docs/roadmap.md`. Open design questions: `spec/open-issues.md` (OI-12 to OI-19).
