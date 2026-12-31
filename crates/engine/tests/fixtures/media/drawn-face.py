"""Draws the face that the golden frames and preview strips of the retouch effects show, and writes where its
parts are: drawn-face.png and drawn-face.points (the table of app_core::faces). Needs numpy and Pillow.

A drawing, so that no picture of a real person is retouched or reshaped here."""

import numpy as np
from PIL import Image

SIZE, FINE = 480, 3
rng = np.random.default_rng(1040)
y, x = np.mgrid[0 : SIZE * FINE, 0 : SIZE * FINE] / FINE
MIDDLE = 240.0


def ring(n, at):
    return np.array([at(2 * np.pi * i / n) for i in range(n)])


def outline(t):
    jaw = max(-np.cos(t), 0.0)
    return MIDDLE + 112 * np.sin(t) * (1 - 0.16 * jaw**1.5), 250 - 152 * np.cos(t)


def lens(cx, cy, half, up, down, turn=1):
    """From one corner along the lower edge to the other and back along the upper one."""

    def at(t):
        return cx - turn * half * np.cos(t), cy + (down if np.sin(t) > 0 else up) * np.sin(t)

    return at


oval = ring(36, outline)
lips = ring(20, lens(MIDDLE, 334, 46, 17, 22))
mouth = ring(20, lens(MIDDLE, 333, 37, 5, 12))
eye_a, eye_b = ring(16, lens(192, 226, 25, 12, 9)), ring(16, lens(288, 226, 25, 12, 9, -1))
u = np.linspace(-1, 1, 5)
upper = np.stack([192 + 31 * u, 193 + 7 * u**2 - 3 * u], 1)
brow_a = np.concatenate([upper, upper[::-1] + [0, 9]])
brow_b = brow_a * [-1, 1] + [480, 0]
singles = [(192, 226), (288, 226), (240, 280), (240, 222), (219, 290), (261, 290), (174, 288), (306, 288)]
points = np.concatenate([oval, lips, mouth, eye_a, eye_b, brow_a, brow_b, singles])
assert points.shape == (136, 2)


def inside(polygon, soft=1.0):
    """1 inside, 0 outside, `soft` pixels wide."""
    near, odd = np.full(x.shape, 1e9), np.zeros(x.shape, bool)
    for a, b in zip(polygon, np.roll(polygon, 1, 0)):
        e, w = b - a, (x - a[0], y - a[1])
        k = np.clip((w[0] * e[0] + w[1] * e[1]) / max(e @ e, 1e-9), 0, 1)
        near = np.minimum(near, (w[0] - e[0] * k) ** 2 + (w[1] - e[1] * k) ** 2)
        if a[1] != b[1]:
            odd ^= ((a[1] > y) != (b[1] > y)) & (x < e[0] * w[1] / e[1] + a[0])
    d = np.sqrt(near) * np.where(odd, 1, -1)
    return np.clip(d / soft + 0.5, 0, 1)[..., None]


def blob(cx, cy, rx, ry=None):
    return np.exp(-(((x - cx) / rx) ** 2) - ((y - cy) / (ry or rx)) ** 2)[..., None]


def put(picture, mask, colour):
    return picture + (np.array(colour, float) - picture) * mask


# A striped wall shows how far a reshape bends the background.
wall = np.where((x // 24 + y // 24) % 2 == 0, 1.0, 0.86)[..., None]
picture = wall * np.array([128, 150, 168.0])
hair = np.clip(1.2 - np.hypot((x - MIDDLE) / 142, (y - 205) / 150) ** 6, 0, 1)[..., None]
picture = put(picture, hair, [66, 44, 34])
picture = put(picture, inside(np.array([(195, 340), (285, 340), (300, 480), (180, 480)]), 3), [186, 132, 108])
skin = np.array([214, 160, 134.0]) * (1.08 - 0.2 * ((x - 205) / 130) ** 2 - 0.12 * ((y - 230) / 160) ** 2)[..., None]
skin = skin - 26 * blob(256, 268, 9, 40) - 20 * blob(MIDDLE, 303, 24, 5) - 14 * blob(MIDDLE, 372, 30, 6)
grain = np.asarray(Image.fromarray(rng.normal(0, 1, (SIZE, SIZE))).resize(x.shape[::-1], Image.BICUBIC))
skin = skin + 5 * grain[..., None]
for _ in range(70):  # freckles and spots
    cx, cy = rng.uniform(140, 340), rng.uniform(140, 390)
    skin = skin - np.array([18, 38, 34]) * blob(cx, cy, rng.uniform(1.2, 3.2)) * rng.uniform(0.4, 1)
picture = put(picture, inside(oval, 1.5), 0) + skin * inside(oval, 1.5)
for brow in (brow_a, brow_b):
    picture = put(picture, inside(brow, 3) * 0.85, [70, 46, 36])
for eye, cx in ((eye_a, 192), (eye_b, 288)):
    iris = np.hypot(x - cx, y - 225)[..., None]
    ball = put(np.full(picture.shape, [206, 192, 184.0]), np.clip(10.5 - iris, 0, 1), [92, 108, 74])
    ball = put(put(ball, np.clip(5 - iris, 0, 1), [18, 14, 14]), blob(cx - 3, 221, 2), [255, 255, 255])
    picture = put(picture, inside(eye, 1.5), 0) + ball * inside(eye, 1.5)
picture = put(picture, inside(lips, 1.5), [178, 98, 92])
teeth = put(np.full(picture.shape, [212, 194, 146.0]), (np.abs((x - 240) % 11 - 5.5) > 5)[..., None] * 0.35, [120, 80, 60])
picture = put(picture, inside(mouth, 1.2), 0) + teeth * inside(mouth, 1.2)

fine = np.clip(picture, 0, 255).reshape(SIZE, FINE, SIZE, FINE, 3).mean((1, 3))
Image.fromarray(fine.round().astype(np.uint8)).save("drawn-face.png", optimize=True)

table = np.zeros((4, 273))
table[0, 0] = 1
table[0, 1:] = ((points / SIZE + 0.5) / 2).ravel()
(table * 65535).round().astype(">u2").tofile("drawn-face.points")
