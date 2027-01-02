"""Writes the C3D fixtures and prints the truth the tests hold, with py-c3d
(`pip install c3d`, 0.6.0) as the reference reader and writer.

    python generate.py                  # writes tiny_real.c3d and tiny_int.c3d
    python generate.py some/*.c3d       # prints the truth of other files

The truth of a file is an FNV-1a hash over every point of every frame: the
bits of x, y, z and the residual as 32-bit floats, little end first, the
residual -1 where the point was not seen.
"""
import io
import os
import sys

import c3d
import numpy as np


def truth(path):
    with open(path, 'rb') as f:
        r = c3d.Reader(f)
        h = 0xcbf29ce484222325
        frames = unseen = 0
        analog_sum = 0.0
        analog_shape = None
        for _, points, analog in r.read_frames():
            frames += 1
            unseen += int((points[:, 3] < 0).sum())
            for b in np.ascontiguousarray(points[:, :4], dtype='<f4').tobytes():
                h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
            analog_sum += float(np.asarray(analog, dtype=np.float64).sum())
            analog_shape = analog.shape
        labels = [l.strip() for l in r.point_labels][:r.point_used]
        print(os.path.basename(path), 'points', r.point_used, 'frames', frames, 'first', r.first_frame,
              'rate', r.point_rate, 'unseen', unseen, 'hash', hex(h))
        print('  labels', labels[:4], 'analog', analog_shape, 'rate', r.analog_rate, 'sum', analog_sum)


def tiny(path, scale):
    w = c3d.Writer(point_rate=120.0, analog_rate=240.0, point_scale=scale)
    rng = np.random.default_rng(7)
    for f in range(6):
        points = np.zeros((4, 5), np.float32)
        # Whole numbers of scale units, so that both formats hold them exactly.
        points[:, :3] = np.round(rng.uniform(-900, 900, (4, 3)) / 0.25) * 0.25
        points[:, 3] = 0.0
        points[:, 4] = 3
        if f in (2, 3):
            points[1, :] = (0, 0, 0, -1, -1)      # marker B lost for two frames
        analog = np.round(rng.uniform(-100, 100, (2, 2))).astype(np.float32)
        w.add_frames([(points, analog)])
    w.set_point_labels(['A', 'B', 'C', 'LONGER_NAME'])
    w.set_analog_labels(['FX', 'FY'])
    with open(path, 'wb') as f:
        w.write(f)


if __name__ == '__main__':
    here = os.path.dirname(os.path.abspath(__file__))
    paths = sys.argv[1:]
    if not paths:
        tiny(os.path.join(here, 'tiny_real.c3d'), -1.0)
        tiny(os.path.join(here, 'tiny_int.c3d'), 0.25)
        paths = [os.path.join(here, n) for n in ('tiny_real.c3d', 'tiny_int.c3d')]
    for p in paths:
        truth(p)
