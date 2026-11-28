"""Tests for tools/make_vectors.py. Run: python3 -m unittest discover -s tools"""
import json
import unittest

import make_vectors


class VectorTests(unittest.TestCase):
    def test_vectors_up_to_date(self):
        self.assertEqual(make_vectors.main(["--check"]), 0)

    def test_partial_input_never_gives_a_wrong_frame(self):
        # Fed byte by byte, a receiver may only ever have passed on the first frames of the final list.
        for vector in json.loads((make_vectors.VECTOR_DIR / "streams.json").read_text())["vectors"]:
            data = bytes.fromhex(vector["input"])
            for end in range(len(data) + 1):
                frames = [frame.hex() for frame in make_vectors.parse_stream(data[:end], vector["max_payload"])[0]]
                self.assertEqual(frames, vector["frames"][:len(frames)], f"{vector['name']} at byte {end}")

    def test_unfinished_frame_waits(self):
        frame = make_vectors.make_frame(0x0001, 1, b"hi")
        self.assertEqual(make_vectors.parse_stream(frame[:-1], 128), ([], 0, 0))


if __name__ == "__main__":
    unittest.main()
