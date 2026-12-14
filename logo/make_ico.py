"""Packs icon/feather-<size>.png into feather.ico (PNG-compressed entries, Windows Vista and later)."""
import struct
from pathlib import Path

here = Path(__file__).parent
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
blobs = [(here / "icon" / f"feather-{n}.png").read_bytes() for n in sizes]
offset = 6 + 16 * len(sizes)
head = struct.pack("<HHH", 0, 1, len(sizes))
entries = b""
for n, blob in zip(sizes, blobs):
    entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(blob), offset)
    offset += len(blob)
(here / "feather.ico").write_bytes(head + entries + b"".join(blobs))
print("feather.ico", offset, "bytes,", len(sizes), "sizes")
