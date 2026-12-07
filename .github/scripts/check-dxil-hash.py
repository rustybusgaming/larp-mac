"""Checks that every DXIL container in a folder carries the hash D3D12
checks (apps/larp/build.rs writes it when dxc could not sign).

    python3 check-dxil-hash.py FOLDER

The hash is MD5 over the container after its hash field, except that the
last block carries the bit count first and 2 * bytes + 1 last instead of
standard MD5 padding (larp-shader's emit/container.rs).
"""

import math
import pathlib
import struct
import sys

S = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21]
K = [int(abs(math.sin(i + 1)) * 2**32) & 0xFFFFFFFF for i in range(64)]
M = 0xFFFFFFFF


def rotl(x, n):
    return ((x << n) | (x >> (32 - n))) & M


def block(state, chunk):
    x = struct.unpack("<16I", chunk)
    a, b, c, d = state
    for i in range(64):
        r = i // 16
        if r == 0:
            f, g = (b & c) | (~b & d), i
        elif r == 1:
            f, g = (d & b) | (~d & c), (5 * i + 1) % 16
        elif r == 2:
            f, g = b ^ c ^ d, (3 * i + 5) % 16
        else:
            f, g = c ^ (b | (~d & M)), (7 * i) % 16
        rotated = rotl((a + (f & M) + K[i] + x[g]) & M, S[r * 4 + i % 4])
        a, b, c, d = d, (b + rotated) & M, b, c
    return [(s + v) & M for s, v in zip(state, (a, b, c, d))]


def container_hash(data):
    n = len(data)
    left = n % 64
    bits = struct.pack("<I", (n << 3) & M)
    if left < 56:
        tail = bits + data[n - left :] + b"\x80"
        tail = tail.ljust(60, b"\0")
    else:
        tail = (data[n - left :] + b"\x80").ljust(64, b"\0") + bits
        tail = tail.ljust(124, b"\0")
    tail += struct.pack("<I", ((n << 1) | 1) & M)
    state = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476]
    whole = data[: n - left] + tail
    for at in range(0, len(whole), 64):
        state = block(state, whole[at : at + 64])
    return struct.pack("<4I", *state)


def main():
    if sys.argv[1:2] == ["--selftest"]:
        # Hashes of bytes(i % 251 for i in range(n)), one per line, for
        # comparing with the Rust copies.
        for n in range(300):
            print(container_hash(bytes(i % 251 for i in range(n))).hex())
        return 0
    files = sorted(pathlib.Path(sys.argv[1]).glob("*.dxil"))
    bad = []
    for f in files:
        data = f.read_bytes()
        if data[:4] != b"DXBC" or data[4:20] != container_hash(data[20:]):
            bad.append(f.name)
    print(f"{len(files)} containers, {len(bad)} without the right hash")
    for name in bad:
        print(f"  {name}")
    return 1 if bad or not files else 0


if __name__ == "__main__":
    sys.exit(main())
