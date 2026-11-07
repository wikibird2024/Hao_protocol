# haolink growth rules

Author: Hao Tran · Status: 🟡 draft

How haolink changes without breaking old boards or old tools. A change that breaks one of these rules is
not allowed; make a new message instead.

```
 frame (frame.md)           FROZEN    ── a new version only if the frame itself must change
 core messages 0x0001-00FF  ADD-ONLY  ── new ids, new fields at the end
 modules / project ids      ADD-ONLY  ── same rules, owned by the module or project
```

## The rules

| # | Rule | Why |
|---|---|---|
| 1 | New fields only **at the end** of a payload | Old fields keep their offsets |
| 2 | Reader: missing fields at the end read as **0** | A new tool works with an old board |
| 3 | Reader: extra bytes at the end are **ignored** | An old tool works with a new board |
| 4 | So a new field's 0 must mean "not used / old behaviour" | Rule 2 then gives the right meaning |
| 5 | Never reuse or change the meaning of an id, field, status or code. Mark it `deprecated` and keep its place | Old code reads old meanings forever |
| 6 | A message ending in `bytes` or `str` can't grow. Plan for it: put fixed fields first, or make a new message | Nothing can be added after "the rest" |
| 7 | Reserved bits and bytes are sent as 0. A device that gets a non-zero one replies `unsupported` | Lets the frame gain options later, safely |
| 8 | Wrong meaning > missing feature: when unsure, refuse (`bad_param`, `unsupported`), never guess | Safety on real hardware |

## Example: adding a field

`MotorMove` v1: `axis: u8, target_steps: i32`. Later we add `speed_sps: u32` (0 = default speed).

| Host | Board | What happens |
|---|---|---|
| old | old | 5 bytes, fine |
| new | old | Board reads 5 bytes and ignores 4 extra (rule 3): default speed |
| old | new | Board reads speed = 0 (rule 2) → default speed (rule 4) |
| new | new | Full feature |

## Schema check (schema_crc)

`GetInfo` returns `schema_crc`: the CRC-32 of the message schema the firmware was built from (the
generator computes it; `0` until the generator exists). The host compares it with the schema it loaded:

| Result | Host does |
|---|---|
| Same | Normal |
| Different | Warns "firmware and schema differ"; the rules above keep it working |
| 0 | No check |

## When the frame version changes

Only if the frame layout itself must change, which these rules try to avoid. A version-1 device drops
frames with any other version, so a host always starts with a version-1 `GetInfo`, reads
`proto_version`, and only then uses a newer frame.
