# HaoLink Specification — Part 3: Evolution and Versioning

| Document | HLS-3 Evolution |
|---|---|
| Protocol version | 1 |
| Document version | 0.6 (draft) |
| Date | 2026-11-28 |
| Author | Hao Tran |
| Status | 🟡 Draft |

Conventions and terms: Part 0 §3-§4.

## 1. Scope

This part defines how HaoLink may change without breaking existing hosts and devices. A change that
breaks a rule here is not allowed; define a new message instead.

```
 Frame (Part 1)              FROZEN    ── changes only with a new protocol version (§6)
 Core messages 0x0001-00FF   ADD-ONLY  ── new ids; new fields at the end
 Module and project ids      ADD-ONLY  ── same rules, owned by the module or project
```

## 2. Rules for messages

| # | Rule |
|---|---|
| 2.1 | A new field MUST be added only at the **end** of a payload |
| 2.2 | A receiver MUST read missing fields at the end as **0** |
| 2.3 | A receiver MUST **ignore** extra bytes after the fields it knows |
| 2.4 | So the value 0 of a new field MUST mean "not used" or "the old behaviour" |
| 2.5 | An id, field, status code, fault code or type code MUST NOT be reused or change meaning. A retired one is marked `deprecated` and keeps its place |
| 2.6 | A field MUST NOT change its type or size |
| 2.7 | A payload that ends in `bytes` cannot grow (2.1). Put fixed fields first, or define a new message. A `str` carries its own length, so fields MAY follow it |
| 2.8 | A field that the receiver needs and is missing (shorter than its first version) → `bad_length` |
| 2.9 | A message's repeat-safe mark (Part 2 §4) MUST NOT change: old devices would cache, or not cache, the wrong requests |

Rule 2.2 applies only to fields added after a message's first version; the first version's fields are
always required (rule 2.8).

## 3. Example (informative)

`MotorMove` version 1: `axis: u8`, `target_steps: i32`. Later `speed_sps: u32` is added
(0 = default speed).

| Host | Device | Result |
|---|---|---|
| old | old | 5 bytes; normal |
| new | old | Device reads 5 bytes and ignores 4 extra (rule 2.3): default speed |
| old | new | Device reads `speed_sps` = 0 (rule 2.2) → default speed (rule 2.4) |
| new | new | Requested speed |

## 4. Schema check

1. `GetInfo.schema_crc` (Part 2 §5.2) is the CRC-32 of the canonical schema the firmware was built
   from. The schema format and its canonical form are defined in Part 4 §6. A device built without a
   schema sends `0`.
2. A host that knows its own schema CRC SHOULD compare the two after GetInfo:

| Result | Host action |
|---|---|
| Equal | Normal |
| Different | SHOULD warn "firmware and schema differ"; the rules in §2 keep the link working |
| `0` on either side | No check |

3. `tools/haolink_gen.py --base OLD.toml` checks the rules of §2 between two versions of a schema
   (Part 4 §4). A schema change SHOULD pass this check against the last release before it is merged.
4. A host that talks to many kinds of devices (a phone app, a monitor) MAY keep many schema files and
   pick the one whose CRC equals the device's `schema_crc`. With no match it SHOULD use only the core
   messages and say that it does not know the device's own messages.
5. A device does not send its schema over the link in version 1. Informative: MAVLink's component
   metadata works the same way: a ground station caches the metadata files and fetches them again only
   when their CRC changes.

## 5. Reserved space

1. Reserved bits and bytes (Part 1 §3, §4) MUST be sent as 0.
2. A future feature that needs them is defined in a later document version, and a sender MUST use it
   only after `GetInfo` shows the device supports it.
3. A device that receives a non-zero reserved bit or byte answers `unsupported` (Part 1 §8.3), so an
   old device never misreads a new feature.

## 6. Protocol version

1. The protocol version (frame byte 2) changes only if the frame layout itself must change. These rules
   exist to avoid that.
2. A version-1 device drops frames with any other version (Part 1 §8.2).
3. A host MUST therefore start every connection with a version-1 `GetInfo`, read `proto_version`, and use
   a newer frame only if the device reports it.

## 7. Document versions

| Version | Meaning |
|---|---|
| 0.x | Draft: anything may change |
| 1.0 | Frozen: protocol version 1 is final |
| 1.x | Additions under §2 and §5 only; existing devices stay conforming |

## Change history

| Document version | Date | Author | Change |
|---|---|---|---|
| 0.1 | 2026-11-07 | Hao Tran | First draft |
| 0.2 | 2026-11-07 | Hao Tran | Numbered rules; rule 2.6 (no type change) and 2.8 (first-version fields required); reserved-space and document-version rules |
| 0.3 | 2026-11-07 | Hao Tran | Review fix: rule 2.7 limits only `bytes`; a `str` can be followed by new fields (GetInfo can grow) |
| 0.4 | 2026-11-08 | Hao Tran | Rule 2.9: the repeat-safe mark never changes |
| 0.5 | 2026-11-21 | Hao Tran | §4: schema CRC defined by Part 4; growth rules checked by the tool |
| 0.6 | 2026-11-28 | Hao Tran | OI-11: §4 rules 4-5, hosts pick a schema by its CRC |
