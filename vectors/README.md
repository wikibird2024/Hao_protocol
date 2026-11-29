# HaoLink test vectors

Author: Hao Tran

The contract every HaoLink library must pass (Part 0 §8). Written by `tools/make_vectors.py` from the
rules of Part 1 and Part 2. **Do not edit the JSON by hand**: change the spec, then the tool, then run it.

```sh
python3 tools/make_vectors.py          # rewrite vectors/ (byte-identical when nothing changed)
python3 tools/make_vectors.py --check  # fail if vectors/ is stale
```

Every file is `{ "about": "...", "vectors": [ ... ] }`. Bytes are lowercase hex strings; numbers are
JSON integers.

| File | Tests | A library must |
|---|---|---|
| `crc.json` | CRC-32 (Part 1 §7) | Compute `crc` from `input` |
| `frames.json` | One valid frame each | Build `frame` from the header fields + `payload`, and read them back from `frame` |
| `streams.json` | The receiver (Part 1 §8.2) | Feed `input`, get exactly `frames` in order, and count `crc_errors` and `bad_headers` |
| `payloads.json` | Field encoding (Part 2 §3) | Encode `values` to `payload`, and decode `payload` back to `values` |

## crc.json

| Key | Value |
|---|---|
| `input` | The bytes |
| `crc` | CRC-32/ISO-HDLC of `input` |

## frames.json

| Key | Value |
|---|---|
| `version`, `flags`, `msg_id`, `txn`, `dst`, `src`, `status` | Header fields as numbers (Part 1 §3). Reserved bytes are 0 |
| `payload` | Payload bytes |
| `frame` | The whole frame: magic, header, payload, CRC |

## streams.json

| Key | Value |
|---|---|
| `max_payload` | The receiver's `max_payload` for this vector |
| `input` | Bytes arriving on the link |
| `frames` | Whole frames the receiver passes on, in order |
| `crc_errors` | Frames dropped for a wrong CRC |
| `bad_headers` | Headers that failed the checks of Part 1 §8.2 rule 2 (version, kind, length) |

1. Feed `input` twice: all at once, then one byte at a time. Both MUST give the same result.
2. `crc_errors` and `bad_headers` count only these framing checks. On a device, GetStats
   `rx_bad_frames` also counts byte timeouts and reserved bits (Part 1 §8.3), which these vectors do
   not cover.
3. A frame with a reserved bit set and a correct CRC is passed on (`reserved_bit_set`): answering
   `unsupported` is the device's job, not the receiver's.
4. Byte timeouts need a clock, so they are tested by each library's own tests, not by vectors.

## payloads.json

One vector for every core payload that has fields.

| Key | Value |
|---|---|
| `message`, `msg_id` | The core message (`schema/core.toml`) |
| `part` | `request`, `response` or `payload` (events) |
| `values` | Field name → value, in field order. `bytes` as hex, `str` as text, `T[n]` as a list, `bool` as `true`/`false` |
| `payload` | The encoded payload |
| `note` | Only on a second example of the same payload: what it shows |

The core has no signed, `f32` or `u64` fields and no `added` fields yet, so those encodings and the
"missing field = 0" rule (Part 3 rule 2.2) are not covered here; each library tests them on its own until
the core has one.
