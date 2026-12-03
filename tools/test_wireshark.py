"""The generated Wireshark plugin (tools/wireshark/haolink.lua) must decode every frame vector, find
frames between junk bytes, flag a wrong CRC, and put back frames that TCP split. Runs tshark; skipped
when tshark is not installed. Stdlib only."""
import json
import shutil
import struct
import subprocess
import tempfile
import unittest
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLUGIN = ROOT / "tools" / "wireshark" / "haolink.lua"
LINKTYPE_USER0 = 147
LINKTYPE_ETHERNET = 1
TCP_PORT = 7720


def frame_vectors():
    return json.loads((ROOT / "vectors" / "frames.json").read_text())["vectors"]


def pcap(link_type, records):
    out = struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, link_type)
    for index, record in enumerate(records):
        out += struct.pack("<IIII", index, 0, len(record), len(record)) + record
    return out


def tcp_packet(payload, seq, client_to_device):
    ports = (40000, TCP_PORT) if client_to_device else (TCP_PORT, 40000)
    tcp = struct.pack(">HHIIBBHHH", ports[0], ports[1], seq, 0, 5 << 4, 0x18, 65535, 0, 0)
    ip_len = 20 + len(tcp) + len(payload)
    ip = struct.pack(">BBHHHBBH4s4s", 0x45, 0, ip_len, 0, 0x4000, 64, 6, 0, bytes([127, 0, 0, 1]),
                     bytes([127, 0, 0, 1]))
    ethernet = bytes(6) + bytes(6) + b"\x08\x00"
    return ethernet + ip + tcp + payload


def tshark(path, *fields):
    command = ["tshark", "-X", f"lua_script:{PLUGIN}", "-r", str(path), "-T", "fields", "-E", "occurrence=a",
               "-E", "separator=|", "-o", "tcp.check_checksum:FALSE", "-o", "ip.check_checksum:FALSE"]
    for field in fields:
        command += ["-e", field]
    done = subprocess.run(command, capture_output=True, text=True, check=False)
    if done.returncode != 0 or "Lua" in done.stderr and "rror" in done.stderr:
        raise AssertionError(f"tshark failed: {done.stderr}")
    return [line.split("|") for line in done.stdout.splitlines() if line.strip("|")]


@unittest.skipUnless(shutil.which("tshark"), "tshark not installed")
class WiresharkPluginTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)

    def write(self, name, data):
        path = Path(self.folder.name) / name
        path.write_bytes(data)
        return path

    def test_every_frame_vector(self):
        vectors = frame_vectors()
        path = self.write("frames.pcap", pcap(LINKTYPE_USER0, [bytes.fromhex(v["frame"]) for v in vectors]))
        rows = tshark(path, "haolink.msg_id", "haolink.kind", "haolink.txn", "haolink.src", "haolink.crc_ok")
        self.assertEqual(len(rows), len(vectors))
        for row, vector in zip(rows, vectors):
            self.assertEqual(int(row[0], 16), vector["msg_id"], vector["name"])
            self.assertEqual(int(row[1]), vector["flags"] & 3, vector["name"])
            self.assertEqual(int(row[2]), vector["txn"], vector["name"])
            self.assertEqual(int(row[3], 16), vector["src"], vector["name"])
            self.assertIn(row[4], ("1", "True"), vector["name"])

    def test_payload_fields(self):
        payloads = json.loads((ROOT / "vectors" / "payloads.json").read_text())["vectors"]
        get_info = next(v for v in payloads if v["message"] == "GetInfo" and v["part"] == "response")
        payload = bytes.fromhex(get_info["payload"])
        body = struct.pack("<BBHHHBBB3s", 1, 1, len(payload), 0x0002, 7, 0x00, 0x01, 0, bytes(3)) + payload
        frame = b"\xa5\x5a" + body + struct.pack("<I", zlib.crc32(body))
        path = self.write("info.pcap", pcap(LINKTYPE_USER0, [frame]))
        rows = tshark(path, "haolink.get_info.max_payload", "haolink.get_info.name", "haolink.crc_ok")
        self.assertEqual(int(rows[0][0]), int.from_bytes(payload[4:6], "little"))
        self.assertEqual(rows[0][1], payload[25:25 + payload[24]].decode())
        self.assertIn(rows[0][2], ("1", "True"))

    def test_junk_and_bad_crc(self):
        good = [bytes.fromhex(v["frame"]) for v in frame_vectors()[:2]]
        damaged = bytearray(good[0])
        damaged[-1] ^= 0xFF
        record = b"\x00\xa5\x11hello" + good[0] + bytes(damaged) + b"\xa5" + good[1]
        path = self.write("junk.pcap", pcap(LINKTYPE_USER0, [record]))
        rows = tshark(path, "haolink.crc_ok", "haolink.junk")
        self.assertEqual(rows[0][0].split(","), ["1", "0", "1"] if "1" in rows[0][0] else ["True", "False", "True"])
        self.assertTrue(rows[0][1])

    def test_tcp_split_and_joined(self):
        frames = [bytes.fromhex(v["frame"]) for v in frame_vectors()[:3]]
        stream = b"".join(frames)
        cut_one, cut_two = 7, len(frames[0]) + 30  # inside the first header, inside the second frame
        pieces = [stream[:cut_one], stream[cut_one:cut_two], stream[cut_two:]]
        packets, seq = [], 1
        for piece in pieces:
            packets.append(tcp_packet(piece, seq, True))
            seq += len(piece)
        path = self.write("tcp.pcap", pcap(LINKTYPE_ETHERNET, packets))
        rows = tshark(path, "haolink.msg_id")
        found = [int(value, 16) for row in rows for value in row[0].split(",") if value]
        self.assertEqual(found, [v["msg_id"] for v in frame_vectors()[:3]])


if __name__ == "__main__":
    unittest.main()
