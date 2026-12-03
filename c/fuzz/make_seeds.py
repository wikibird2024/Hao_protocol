"""Writes fuzz seeds from vectors/: stream inputs and frames for the receiver; the same frames wrapped
as raw-bytes operations for the device target. Stdlib only."""
import json
import pathlib
import sys

OP_RAW_BYTES = 0
RAW_BYTES_MAX = 64


def main() -> None:
    vectors, receiver_dir, device_dir = (pathlib.Path(arg) for arg in sys.argv[1:4])
    receiver_dir.mkdir(parents=True, exist_ok=True)
    device_dir.mkdir(parents=True, exist_ok=True)
    seeds = []
    for vector in json.loads((vectors / "streams.json").read_text())["vectors"]:
        seeds.append(bytes.fromhex(vector["input"]))
    for vector in json.loads((vectors / "frames.json").read_text())["vectors"]:
        seeds.append(bytes.fromhex(vector["frame"]))
    for index, seed in enumerate(seeds):
        (receiver_dir / f"seed_{index:03}").write_bytes(bytes([7, 0]) + seed)
        script = bytearray()
        for start in range(0, len(seed), RAW_BYTES_MAX - 1):
            piece = seed[start:start + RAW_BYTES_MAX - 1]
            script += bytes([OP_RAW_BYTES, index % 3, len(piece)]) + piece
        (device_dir / f"seed_{index:03}").write_bytes(bytes(script))


if __name__ == "__main__":
    main()
