"""Read both views using one sequence, rejecting concurrent overwrites."""

import os
import struct
import time

from PIL import Image


def paired(call, sample, frames):
    source = sample()
    start = time.monotonic_ns()
    assert call(25, source)[0] == 0
    while time.monotonic_ns() - start < 2_000_000_000:
        f = struct.unpack("32q", frames.recv(256))
        if f[0] == 1 and f[1] == source[1] and f[3] and f[4] >= start and f[31]:
            assert f[30] == source[30] and 1 <= f[31] <= 65
            break
    else:
        raise TimeoutError("no paired frame")
    bases = [(f[6] + i) * 36 * 1024 * 1024 for i in (0, 4)]
    seq = struct.pack("Q", f[2])
    assert all(os.pread(83, 8, base) == seq for base in bases)
    pixels = [os.pread(83, f[14] * f[11], base + 8) for base in bases]
    geometry = os.pread(83, 80 * (f[31] - 1), bases[1] + 4096 * 2160 * 4 + 8 + 256 * 256 * 4)
    assert all(os.pread(83, 8, base) == seq for base in bases)
    images = [Image.frombytes("RGB", (f[10], f[11]), data, "raw", "BGRX", f[14]) for data in pixels]
    return images, list(struct.iter_unpack("10q", geometry))
