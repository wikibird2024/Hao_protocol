# HaoLink Specification — Part 4: Schema Format

| Document | HLS-4 Schema Format |
|---|---|
| Protocol version | 1 |
| Document version | 0.5 (draft) |
| Date | 2026-11-21 |
| Author | Hao Tran |
| Status | 🟡 Draft |

Conventions and terms: Part 0 §3-§4. Types: Part 2 §3. Growth rules: Part 3.

## 1. Scope

This part defines the **schema**: the TOML file that lists a set of messages, their fields and their
codes. A schema is the single source for those facts. Code, the message tables in Part 2, and the
schema CRC (Part 3 §4) are all made from it, so they cannot disagree.

```
 schema/core.toml ─┐                         ┌─► C header      (ids, codes, offsets, message list)
 module .toml ─────┼─► tools/haolink_gen.py ─┼─► Markdown      (Part 2 tables, or a project reference)
 project .toml ────┘   (checks, then writes) └─► schema CRC    (GetInfo.schema_crc)
```

| What | Lives in |
|---|---|
| Ids, fields, types, codes, flags, one-line meanings | The schema (this part) |
| Behaviour: MUST / SHOULD rules, timing, safety | The Markdown parts (Part 1, Part 2) |

## 2. Files

| Schema | `kind` | Message ids (Part 2 §2) | Where it lives |
|---|---|---|---|
| Core | `core` | `0x0001`-`0x00FF` | `schema/core.toml` in this repository |
| Module | `module` | 16 ids from its `block` | `schema/modules/<name>.toml` in this repository |
| Project | `project` | `0x1000`-`0xFFFF` | The project's own repository |

1. Every module and project schema builds on the core schema; a project MAY also list modules in
   `uses`. Ids and names MUST be unique across the core, the modules used and the project.
2. A project pins HaoLink to a release tag (for example as a git submodule) and runs the tool from it.
   Project schemas MUST NOT be added to this repository.
3. A Python 3.11+ program MAY read a schema directly with the standard `tomllib`; only C needs
   generated code.

## 3. File layout

A schema is a TOML 1.0 file with three parts. Unknown keys are errors, so a typo cannot pass silently.

### 3.1 `[schema]`

| Key | Required | Value |
|---|---|---|
| `name` | yes | snake_case. `core` only for the core schema. Also the C prefix of a module or project (`demo` → `DEMO_`) |
| `kind` | yes | `core`, `module` or `project` |
| `block` | module only | First id of the module's 16 ids: a multiple of 16 in `0x0100`-`0x0FF0` |
| `uses` | no, project only | Module names, for example `["motor"]` |
| `doc` | no | One line about the schema |

### 3.2 `[enum.<name>]`: codes

| Key | Required | Value |
|---|---|---|
| `type` | yes | `u8` or `u16` |
| `values` | yes | List of `{ value, name, doc?, deprecated? }`. `name` is snake_case |
| `ranges` | no | List of `{ first, last, label?, doc? }`: reserved or project-owned blocks, for the tables |
| `doc` | no | One line |

Values and ranges MUST NOT overlap. Enum names MUST be unique across all schemas used together.

### 3.3 `[[message]]`

| Key | Required | Value |
|---|---|---|
| `id` | yes | Message id, unique, inside the schema's range (§2) |
| `name` | yes | CamelCase, unique |
| `kind` | yes | `request` or `event` |
| `support` | core only | `required`, `optional` or `conditional` (Part 0 §8) |
| `support_doc` | no | The condition, or a note such as "all four together" |
| `repeat_safe` | requests: yes | `true` or `false` (Part 2 §4). Events MUST NOT have it |
| `broadcast_ok` | no | `true` if the request MAY be broadcast. Default `false`. Events MUST NOT have it |
| `deprecated` | no | `true` for a retired message; it keeps its id (Part 3 rule 2.5) |
| `request`, `response` | requests | Field lists. Missing = empty payload |
| `payload` | events | Field list. Missing = empty payload |
| `doc` | no | One line, shown in a project reference |

### 3.4 Fields

Each field is one inline table: `{ name = "axis", type = "u8", doc = "Axis number" }`.

| Key | Required | Value |
|---|---|---|
| `name` | yes | snake_case, unique within the payload; units in the name (`timeout_ms`) |
| `type` | yes | A type of Part 2 §3: `u8` … `i64`, `f32`, `bool`, `T[n]`, `str`, `bytes` |
| `enum` | no | The enum that lists the field's values; it MUST have the same type |
| `added` | no | `true` for a field added after the message's first version (Part 3 rules 2.2, 2.8) |
| `deprecated` | no | `true` for a retired field; it keeps its place |
| `doc` | no | One line: meaning, unit, special values |

1. `bytes` MUST be the last field.
2. A field without `added` MUST NOT follow a field with `added`.
3. The shortest valid payload (`min_len`) is the size of the fields without `added`; `str` counts 1,
   `bytes` counts 0.

## 4. Checks

`tools/haolink_gen.py` MUST refuse a schema that breaks §2 or §3. With `--base OLD.toml` it also checks
the growth rules of Part 3 §2 against an older version of the same file:

| Change from the old version | Result |
|---|---|
| Message or enum value removed | Refused (rule 2.5): mark it `deprecated` |
| Message name, kind or `repeat_safe` changed | Refused (rules 2.5, 2.9) |
| Existing field renamed, retyped, moved, or `added` changed | Refused (rules 2.1, 2.5, 2.6) |
| New field at the end without `added = true` | Refused (rules 2.2, 2.8) |
| New message, enum value, or field at the end with `added = true` | Allowed |

## 5. Generated text

1. In the Markdown parts, the tool rewrites only the text between `<!-- haolink:KIND NAME -->` and
   `<!-- /haolink -->`. KIND is `summary`, `message` or `enum`. This text MUST NOT be edited by hand.
2. Every core message MUST have a heading "### n.m Name (id)", with the id written as code, and a
   `message` block in Part 2. The tool checks that the name and id match the schema.
3. `--check` changes nothing and fails when a generated file is out of date.

## 6. Canonical form and schema CRC

The schema CRC (`GetInfo.schema_crc`, Part 3 §4) is computed as follows:

1. Parse each schema file of the build. Order: core, then each module in `uses` order, then the project.
2. From each, remove every key named `doc` or ending in `_doc`, at every level.
3. Write the list of the results as JSON: UTF-8, keys sorted, no spaces (separators `,` and `:`),
   non-ASCII characters kept as they are, integers in decimal.
4. The schema CRC is the CRC-32 of those bytes (the CRC of Part 1 §7).

Informative: in Python, `zlib.crc32(json.dumps(schemas, sort_keys=True, separators=(",", ":"),
ensure_ascii=False).encode())`. A change to `doc` text does not change the CRC. Any other change does,
even writing out a default value.

## Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.5 | 2026-11-21 | Hao Tran | First draft: TOML schema as the single source; checks; canonical form for the schema CRC |
