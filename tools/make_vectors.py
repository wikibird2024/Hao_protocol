#!/usr/bin/env python3
"""Write the HaoLink test vectors (vectors/*.json) from the rules of Part 1 and Part 2.

Stdlib + zlib only. It never imports a HaoLink library, so the vectors stay an independent check.
Format: vectors/README.md.

    python3 tools/make_vectors.py          # write vectors/
    python3 tools/make_vectors.py --check  # change nothing; fail if vectors/ is stale
"""
import json
import struct
import sys
import tomllib
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VECTOR_DIR = ROOT / "vectors"
CORE_SCHEMA = ROOT / "schema" / "core.toml"

MAGIC = b"\xa5\x5a"
HEADER_SIZE = 16
CRC_SIZE = 4
REQUEST, RESPONSE, EVENT, NO_REPLY = 0, 1, 2, 0x04
HOST, DEVICE, BROADCAST, EXTRA_HOST = 0x00, 0x01, 0xFF, 0xE1  # 0xE1: a second host (Part 1 §5)
MAX_PAYLOAD = 128  # the smallest max_payload every device must accept (Part 1 §12)
PACK = {"u8": "B", "i8": "b", "u16": "H", "i16": "h", "u32": "I", "i32": "i",
        "u64": "Q", "i64": "q", "f32": "f", "bool": "?"}


# ── Frames (Part 1) ─────────────────────────────────────────────────────────────────────────────

def make_frame(msg_id, txn, payload=b"", flags=REQUEST, dst=DEVICE, src=HOST, status=0, version=1):
    body = struct.pack("<BBHHHBBB3x", version, flags, len(payload), msg_id, txn, dst, src, status) + payload
    return MAGIC + body + struct.pack("<I", zlib.crc32(body))


def parse_stream(data, max_payload):
    """Reference receiver (Part 1 §8.2): (frames, crc_errors, bad_headers). Bytes of an unfinished
    frame at the end are left waiting, not counted."""
    frames, crc_errors, bad_headers, start = [], 0, 0, 0
    while (start := data.find(MAGIC, start)) >= 0 and len(data) - start >= HEADER_SIZE:
        version, flags, length = struct.unpack_from("<BBH", data, start + 2)
        if version != 1 or flags & 0x03 == 3 or length > max_payload:
            bad_headers += 1
            start += 1  # rescan from the byte after the failed A5 (rule 4)
            continue
        end = start + HEADER_SIZE + length + CRC_SIZE
        if end > len(data):
            break
        if zlib.crc32(data[start + 2:end - CRC_SIZE]) != int.from_bytes(data[end - CRC_SIZE:end], "little"):
            crc_errors += 1
            start += 1
            continue
        frames.append(data[start:end])
        start = end
    return frames, crc_errors, bad_headers


def frame_entry(name, note, frame):
    version, flags, _, msg_id, txn, dst, src, status = struct.unpack_from("<BBHHHBBB", frame, 2)
    return {"name": name, "note": note, "version": version, "flags": flags, "msg_id": msg_id, "txn": txn,
            "dst": dst, "src": src, "status": status, "payload": frame[HEADER_SIZE:-CRC_SIZE].hex(),
            "frame": frame.hex()}


def frame_vectors():
    ping = make_frame(0x0001, 1, b"hi")
    ping_reply = make_frame(0x0001, 1, b"hi", flags=RESPONSE, dst=HOST, src=DEVICE)
    # Part 1 Annex A, written out by hand in the spec: an independent check of the whole frame.
    assert ping.hex() == "a55a0100020001000100010000000000" "6869" "f5013a82"
    assert ping_reply.hex() == "a55a0101020001000100000100000000" "6869" "37d11c51"
    return [
        frame_entry("ping_request", "Part 1 Annex A", ping),
        frame_entry("ping_response", "Part 1 Annex A", ping_reply),
        frame_entry("stop_all_broadcast", "Empty payload; dst 0xFF; txn shows the byte order",
                    make_frame(0x0006, 0x1234, dst=BROADCAST)),
        frame_entry("heartbeat_no_reply", "no_reply flag; txn 0xFFFF (wraps to 0 next)",
                    make_frame(0x0003, 0xFFFF, struct.pack("<H", 1500), flags=REQUEST | NO_REPLY)),
        frame_entry("error_response", "Status unknown_msg, empty payload, project msg_id",
                    make_frame(0x1000, 7, flags=RESPONSE, dst=HOST, src=DEVICE, status=1)),
        frame_entry("boot_event", "Event: dst 0x00, txn = event counter 0 after boot, reset_reason watchdog",
                    make_frame(0x0023, 0, bytes([2]), flags=EVENT, dst=HOST, src=DEVICE)),
        frame_entry("extra_host_request", "Second host on a shared link: src 0xE1 (Part 1 §5.1 rule 3)",
                    make_frame(0x0002, 0x0100, src=EXTRA_HOST)),
        frame_entry("extra_host_response", "The response goes back to dst 0xE1 (Part 1 §5 rule 4)",
                    make_frame(0x0002, 0x0100, flags=RESPONSE, dst=EXTRA_HOST, src=DEVICE, status=4)),
    ]


def stream_vectors():
    ping = make_frame(0x0001, 1, b"hi")
    heartbeat = make_frame(0x0003, 2, struct.pack("<H", 1500))
    damaged = ping[:-1] + bytes([ping[-1] ^ 0xFF])
    false_header = MAGIC + struct.pack("<BBH", 1, REQUEST, 10) + bytes(10)  # claims 10 payload bytes
    full = make_frame(0x0001, 3, bytes(range(MAX_PAYLOAD)))
    cases = [
        ("one_frame", "Part 1 Annex A Ping request", [ping], [ping], 0, 0),
        ("two_frames", "Back to back", [ping, heartbeat], [ping, heartbeat], 0, 0),
        ("junk_before", "Idle-line and erased-flash bytes, and an A5 not followed by 5A, are skipped",
         [b"\x00\xff\xff\xa5\x00", ping], [ping], 0, 0),
        ("text_between", "Log text between whole frames is skipped (Part 1 §11.2)",
         [ping, b"boot ok\r\n", heartbeat], [ping, heartbeat], 0, 0),
        ("magic_in_payload", "A5 5A inside a payload is data, not a new frame",
         [make_frame(0x0001, 4, MAGIC * 3), heartbeat], [make_frame(0x0001, 4, MAGIC * 3), heartbeat], 0, 0),
        ("bad_crc", "A damaged frame is dropped; the next one is found", [damaged, heartbeat], [heartbeat], 1, 0),
        ("false_magic", "A5 5A right before a frame: the header check fails (version = 0xA5); "
         "the rescan from the next byte finds the frame (Part 1 §8.2 rule 4)", [MAGIC, ping], [ping], 0, 1),
        ("frame_inside_bad_frame", "A false header claims 10 bytes and swallows the start of a real frame; "
         "its CRC fails and the rescan finds the frame in bytes already received", [false_header, ping], [ping], 1, 0),
        ("version_2", "Version 2 with a correct CRC is not a frame (Part 1 §8.2 rule 2)",
         [make_frame(0x0001, 1, b"hi", version=2), heartbeat], [heartbeat], 0, 1),
        ("kind_3", "Kind 3 is not a frame (Part 1 §8.2 rule 2)",
         [make_frame(0x0001, 1, b"hi", flags=3), heartbeat], [heartbeat], 0, 1),
        ("max_payload_exact", "length = max_payload is accepted", [full], [full], 0, 0),
        ("over_max_payload", "length = max_payload + 1 is not a frame; the rescan skips its bytes",
         [make_frame(0x0001, 3, bytes(MAX_PAYLOAD + 1)), heartbeat], [heartbeat], 0, 1),
        ("empty_payload", "StopAll broadcast, length 0",
         [make_frame(0x0006, 5, dst=BROADCAST)], [make_frame(0x0006, 5, dst=BROADCAST)], 0, 0),
        ("reserved_bit_set", "Correct CRC but flag bit 3 set: the receiver passes it on; the device then "
         "answers unsupported (Part 1 §8.3)", [make_frame(0x0001, 6, b"hi", flags=0x08)],
         [make_frame(0x0001, 6, b"hi", flags=0x08)], 0, 0),
    ]
    vectors = []
    for name, note, parts, frames, crc_errors, bad_headers in cases:
        data = b"".join(parts)
        assert parse_stream(data, MAX_PAYLOAD) == (frames, crc_errors, bad_headers), name
        vectors.append({"name": name, "note": note, "max_payload": MAX_PAYLOAD, "input": data.hex(),
                        "frames": [frame.hex() for frame in frames],
                        "crc_errors": crc_errors, "bad_headers": bad_headers})
    return vectors


def crc_vectors():
    cases = [("check_value", "Part 1 §7", b"123456789"), ("empty", "No bytes", b""),
             ("annex_a", "Bytes 2..17 of the Part 1 Annex A Ping request", make_frame(0x0001, 1, b"hi")[2:-4])]
    assert zlib.crc32(b"123456789") == 0xCBF43926
    return [{"name": name, "note": note, "input": data.hex(), "crc": zlib.crc32(data)} for name, note, data in cases]


# ── Payloads (Part 2) ───────────────────────────────────────────────────────────────────────────

# One vector per core payload that has fields. Values show the byte order and fit each field's meaning.
PAYLOAD_VALUES = {
    ("Ping", "request"): {"data": "6869"},
    ("Ping", "response"): {"data": "6869"},
    ("GetInfo", "response"): {"proto_version": 1, "fw_major": 1, "fw_minor": 2, "fw_patch": 3, "max_payload": 512,
                              "device_type": 0x0102, "schema_crc": 0x12345678, "uid": list(range(0x10, 0x1C)),
                              "name": "hao-board"},
    ("Heartbeat", "request"): {"timeout_ms": 1500},
    ("GetStats", "response"): {"uptime_ms": 123456, "rx_frames": 1000, "tx_frames": 999, "rx_crc_errors": 2,
                               "rx_bad_frames": 3, "rx_overflows": 0, "dropped_events": 1},
    ("Reset", "request"): {"mode": 1},
    ("ParamGet", "request"): {"param_id": 0x0102},
    ("ParamGet", "response"): {"param_id": 0x0102, "type": 4, "value": "e8030000"},  # u32 1000
    ("ParamSet", "request"): {"param_id": 0x0103, "type": 8, "value": "0000c03f"},   # f32 1.5
    ("ParamSet", "response"): {"param_id": 0x0103, "type": 8, "value": "0000c03f"},
    ("Log", "payload"): {"level": 2, "text": "68656c6c6f"},                          # "hello"
    ("Fault", "payload"): {"fault_code": 0x0001, "is_active": True, "detail": ""},
    ("JobDone", "payload"): {"request_msg_id": 0x1000, "request_txn": 0x1234, "status": 0, "result": ""},
    ("Boot", "payload"): {"reset_reason": 2},
    ("UpgradeBegin", "request"): {"image_size": 65536, "image_crc": 0xDEADBEEF, "target": 0},
    ("UpgradeBegin", "response"): {"max_chunk": 256},
    ("UpgradeWrite", "request"): {"offset": 256, "data": "00112233"},
    ("UpgradeWrite", "response"): {"next_offset": 260},
}


# More vectors for payloads that need a second example: (message, part, note, values).
EXTRA_PAYLOADS = [
    ("ParamSet", "request", "Type 10 str: value is a u8 length, then UTF-8 (Part 2 §6.3 rule 4)",
     {"param_id": 0x0200, "type": 10, "value": "0768616f2d6c6162"}),                # "hao-lab"
    ("ParamSet", "response", "Write-only parameter: empty value (Part 2 §6.4 rule 2)",
     {"param_id": 0x0201, "type": 10, "value": ""}),
    ("Fault", "payload", "link_lost: detail is the host address, here 0xE1 (Part 2 §5.3 rule 4)",
     {"fault_code": 0x0001, "is_active": True, "detail": "e1"}),
]


def encode_field(type_name, value):
    if type_name == "bytes":
        return bytes.fromhex(value)
    if type_name == "str":
        text = value.encode()
        return bytes([len(text)]) + text
    if type_name.endswith("]"):
        item = type_name.split("[")[0]
        return b"".join(struct.pack("<" + PACK[item], one) for one in value)
    return struct.pack("<" + PACK[type_name], value)


def payload_vectors():
    schema = tomllib.loads(CORE_SCHEMA.read_text(encoding="utf-8"))
    vectors, covered = [], set()
    for message in schema["message"]:
        for part in ("request", "response", "payload"):
            fields = message.get(part, [])
            if not fields:
                continue
            key = (message["name"], part)
            values = PAYLOAD_VALUES[key]  # KeyError: a core payload has no vector yet; add one above
            assert list(values) == [field["name"] for field in fields], f"{key}: fields differ from the schema"
            covered.add(key)
            payload = b"".join(encode_field(field["type"], values[field["name"]]) for field in fields)
            vectors.append({"message": message["name"], "msg_id": message["id"], "part": part,
                            "values": values, "payload": payload.hex()})
    assert covered == set(PAYLOAD_VALUES), f"no such payload in the schema: {set(PAYLOAD_VALUES) - covered}"
    by_name = {message["name"]: message for message in schema["message"]}
    for name, part, note, values in EXTRA_PAYLOADS:
        fields = by_name[name][part]
        assert list(values) == [field["name"] for field in fields], f"{name} {part}: fields differ from the schema"
        payload = b"".join(encode_field(field["type"], values[field["name"]]) for field in fields)
        vectors.append({"message": name, "msg_id": by_name[name]["id"], "part": part, "note": note,
                        "values": values, "payload": payload.hex()})
    return vectors


# ── Files ───────────────────────────────────────────────────────────────────────────────────────

def outputs():
    about = "HaoLink test vectors, written by tools/make_vectors.py. Do not edit. Format: vectors/README.md"
    files = {"crc.json": crc_vectors(), "frames.json": frame_vectors(),
             "streams.json": stream_vectors(), "payloads.json": payload_vectors()}
    return {VECTOR_DIR / name: json.dumps({"about": about, "vectors": vectors}, indent=2, ensure_ascii=False) + "\n"
            for name, vectors in files.items()}


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    check = argv == ["--check"]
    if argv and not check:
        print(__doc__)
        return 2
    stale = []
    for path, text in outputs().items():
        if path.exists() and path.read_text(encoding="utf-8") == text:
            continue
        stale.append(path.relative_to(ROOT))
        if not check:
            path.parent.mkdir(exist_ok=True)
            path.write_text(text, encoding="utf-8")
    if check and stale:
        print("stale: " + ", ".join(map(str, stale)) + "  (run python3 tools/make_vectors.py)")
        return 1
    print("vectors " + ("up to date" if not stale else "written: " + ", ".join(map(str, stale))))
    return 0


if __name__ == "__main__":
    sys.exit(main())
