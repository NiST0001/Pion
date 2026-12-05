"""Author-time only: python draw_dawn.py [output.png]. No runtime use.
Drawn from scratch; the upper-left Oneiron exploration is a visual reference only.
Generated with NumPy 2.5.5 and Pillow 13.0.0; no input files.
"""

import sys
from pathlib import Path

import numpy as np
from PIL import Image

W, H = 1600, 900
X = np.arange(W)[None, :]
Y = np.arange(H)[:, None]
RNG = np.random.default_rng(619)


def bell(d):
    return np.exp(-d * d)


def grain(pitch):
    cells = RNG.uniform(-1, 1, (H // pitch + 2, W // pitch + 2)).astype('float32')
    return np.asarray(Image.fromarray(cells).resize((W, H), Image.Resampling.BICUBIC))


def add(light, tint):
    rgb[:] += light[..., None] * tint


def tile(x, y, size, light, tint=(1, 1, 1), spread=0):
    # Soft light inside a square texel, with hard placement and no shape stretching.
    left, top = x - size // 2, y - size // 2
    x0, x1 = max(0, left), min(W, left + size)
    y0, y1 = max(0, top), min(H, top + size)
    if x0 >= x1 or y0 >= y1:
        return
    dx = (X[:, x0:x1] - left + .5) / size - .5
    dy = (Y[y0:y1, :] - top + .5) / size - .5
    light = light * (1 + spread * (.42 - (2 * dx) ** 2 - (2 * dy) ** 2))
    rgb[y0:y1, x0:x1] += light[..., None] * tint


# Graphite sky and sleeping water. Keep most of the canvas available to the UI.
shade = (11 + 1.65 * grain(220) + .7 * grain(62) + .34 * grain(17)
         + 1.7 * bell((Y - 370) / 370) - 1.25 * bell((Y - 731) / 85))
rgb = shade[..., None] * np.array([1.025, 1, .975])

# Broken shelf: clustered slabs with a few larger facets, smaller trailing tesserae.
# Each square is picked against a jagged axis and independently mottled, so the
# falloff comes from tile density and tone instead of a filled diagonal silhouette.
SHELF = ((72, 150), (130, 162), (175, 185), (219, 204), (266, 223),
         (325, 253), (358, 289), (408, 311), (460, 335), (505, 347),
         (561, 367), (626, 396), (680, 421), (760, 454), (830, 474), (912, 494))
SX, SY = zip(*SHELF)


def shelf_profile(x, y):
    center = np.interp(x, SX, SY)
    # A few asymmetric pockets along the leading and lower edges.
    center += 5 * np.sin(x * .059) + 3 * np.sin(x * .147)
    width = np.interp(x, [70, 180, 325, 460, 620, 900], [25, 47, 50, 30, 24, 12])
    width *= .94 + .18 * np.sin(x * .043 + .5)
    along = np.interp(x, [50, 90, 164, 245, 326, 460, 570, 740, 918],
                      [0, .18, .32, .50, 1, .64, .43, .20, 0])
    across = (y - center) / width
    return along * bell(across + .16), along * bell(across * .51 - .1)


ridge, fringe = shelf_profile(X, Y)
add(2.4 * ridge + 1.15 * fringe, np.array([1, 1, 1.016]))
for x in range(72, 918, 24):
    center = np.interp(x, SX, SY)
    for y in range(24 * int((center - 106) / 24), int(center + 111), 24):
        body, edge = shelf_profile(x, y)
        if RNG.random() < edge * .64:
            tile(x, y, 23, edge * RNG.uniform(3, 9), (1, 1, 1.014), .18)
        large = RNG.random() < body * .55 and 172 < x < 497
        for dx, dy in ([(0, 0)] if large else [(-6, -6), (6, -6), (-6, 6), (6, 6)]):
            u, v = x + dx, y + dy
            body, edge = shelf_profile(u, v)
            if large or RNG.random() < .66 * body + .34 * edge:
                light = (2 + 60 * body ** 1.24) * RNG.uniform(.33, 1.2)
                tile(u, v, 23 if large else 11, light, (.99, 1, 1.018), .21)
            if not large:
                for i, j in [(-3, -3), (3, -3), (-3, 3), (3, 3)]:
                    if RNG.random() < .51 * edge:
                        tile(u + i, v + j, 5, (3 + 28 * edge) * RNG.random() ** .65,
                             (.99, 1, 1.02), .16)

# Small chips graduate into the sky around the shelf and its dwindling tail.
for _ in range(335):
    x = int(RNG.uniform(72, 947))
    y = int(np.interp(x, SX, SY) + RNG.normal(-3, 43))
    body, edge = shelf_profile(x, y)
    if RNG.random() < edge * 1.1 and body < .68:
        tile(x, y, int(RNG.integers(2, 6)), RNG.uniform(3, 34) * edge ** .55)

# Near water in the bottom right, suggested by only a few dim graphite facets.
for size in (24, 12):
    for y in range(804 + size // 2, H, size):
        for x in range(696 + size // 2, W, size):
            lip = 900 - 56 * ((x - 690) / 910) ** 1.4 + 4 * np.sin(x / 41)
            strength = np.clip((y - lip) / 37, 0, 1) * (x / W) ** 2
            if RNG.random() < strength * .85:
                tile(x, y, size - 1, strength * RNG.uniform(1, 10), spread=.16)

# Light pooled in the surface cells. Position-dependent spill within each
# square preserves a soft value progression with small steps at cell seams.
def pooled_light(x, y, warm):
    dy = y - 619
    if warm:
        dx = x - 1072 + .16 * dy
        return (7 * bell(dx / 90) * bell((dy + 13) / 53)
                + 21 * bell(dx / 39) * bell((dy + 4) / 21)
                + 40 * bell(dx / 13) * bell((dy + 1) / 9)
                + 9 * bell(dx / 43) * bell((dy - 20) / 32))
    dx = x - 824 + .36 * dy
    return (6 * bell((x - 751) / 147) * bell((dy + 26) / 40)
            + 13 * bell(dx / 71) * bell((dy - 9) / 21)
            + 23 * bell(dx / 25) * bell((dy - 8) / 8))


for warm in (False, True):
    tint = np.array([1, .48, .21] if warm else [.985, 1, 1.02])
    field = pooled_light(X, Y, warm)
    add(.20 * field, tint)
    for pitch, weight in [(24, .22), (8, .58)]:
        xc = ((X - 1072 + pitch // 2) // pitch) * pitch + 1072
        yc = ((Y - 619 + pitch // 2) // pitch) * pitch + 619
        jitter = RNG.uniform(.78, 1.20, (H // pitch + 3, W // pitch + 3))
        bias = jitter[(yc - yc.min()) // pitch, (xc - xc.min()) // pitch]
        recess = (np.maximum(abs(X - xc + .5), abs(Y - yc + .5)) * (2 / pitch)) ** 2
        add(weight * (.64 * pooled_light(xc, yc, warm) + .36 * field)
            * bias * (1 - .21 * recess), tint)


def shoulder(x, center, offsets, rise):
    d = x - center
    return np.interp(d, offsets, rise, left=0, right=0)


def crest(x):
    rise = (shoulder(x, 365, [-80, -58, -43, -22, -8, 12, 41, 71], [0, 2, 7, 16, 22, 19, 8, 0])
            + shoulder(x, 663, [-58, -30, -15, 0, 15, 38, 60], [0, 1, 6, 12, 10, 4, 0])
            + shoulder(x, 1390, [-86, -60, -35, -16, 8, 33, 61, 85], [0, 3, 12, 21, 25, 20, 8, 0]))
    return 619 - 3 * int(np.rint(rise / 3))


# A broken horizon with three low shoulders. Highlights come in little groups;
# the trough between the silver and amber patches stays dark.
for x in range(16, W, 8):
    y = crest(x)
    silver = bell((x - 819) / 78)
    warm = bell((x - 1072) / 65)
    far = (.58 * bell((x - 355) / 147) + .35 * bell((x - 664) / 66)
           + .31 * bell((x - 1375) / 154))
    pattern = .46 + .28 * np.sin(x / 31) + .17 * np.sin(x / 10.6)
    neutral = 8 + (29 + 67 * (619 - y) / 24) * far + (94 + 34 * pattern) * silver
    ember = 126 * warm * (.55 + .45 * bell((x - 1072) / 24))
    if RNG.random() < .54 + .45 * max(silver, warm, far, .83 * (y != 619)):
        size = 4 if max(silver, warm) > .58 else int(RNG.integers(2, 4))
        tile(x, y, size, neutral * RNG.uniform(.47, 1.13) + 9 * pattern,
             (1, 1, 1.016), .12)
        if ember > 2:
            tile(x, y, size, ember * RNG.uniform(.63, 1.10), (1, .57, .29), .12)
    # Quiet granules riding just above the horizon dissolve into the coarse field.
    for offset in (7, 15, 23, 31):
        if RNG.random() < (.64 * silver + .56 * warm + .24 * far) * (1 - offset / 44):
            size = int(RNG.integers(2, 5))
            tile(x + 1, y - offset, size, RNG.uniform(2, 12) * (1 - offset / 44)
                 * (silver + .47 * far), spread=.18)
            tile(x + 1, y - offset, size, RNG.uniform(2, 24) * (1 - offset / 44)
                 * warm, (1, .48, .23), .18)
    # The wash under the first crest falls into small offset runs.
    for row in range(1, 10):
        ripple = 0 if row < 3 else int(np.rint(1.8 * np.sin(x / 24 - row * .71)))
        v = y + row * 8 + ripple
        u = x + (row % 2) * 3
        slip = .36 * (v - 619)
        sheen = bell((u - 827 + slip) / (57 + row * 3)) * bell((v - 625) / 34)
        fire = bell((u - 1073 + .4 * slip) / max(12, 47 - row * 3)) * bell((v - 624) / 36)
        flecks = .5 + .3 * np.sin(x / 18 - row * .81) + .2 * np.sin(x / 41 + row * 1.1)
        probability = .39 * (1 - row / 10) * (.47 + .53 * pattern) + .59 * max(sheen, fire)
        if RNG.random() < probability:
            neutral = (4 + 10 * far) * (1 - row / 11) + 114 * sheen * flecks
            size = 4 if sheen > .54 or fire > .58 else int(RNG.integers(2, 4))
            tile(u, v, size, neutral, (.98, 1, 1.035), .10)
            if fire > .03:
                tile(u, v, size, 120 * fire * RNG.uniform(.29, .9), (1, .44, .12), .13)

# Hand-set the brightest tiles in the surf and the tiny incandescent core.
def highlight(x, y, size, color):
    left, top = x - size // 2, y - size // 2
    rgb[top:top + size, left:left + size] = color


for x, y, size, value in [(811, 627, 4, 157), (819, 627, 4, 231), (827, 627, 4, 203),
                          (835, 627, 3, 145), (808, 635, 3, 106), (824, 635, 4, 177),
                          (811, 643, 3, 129), (827, 643, 3, 100), (816, 651, 3, 108),
                          (795, 659, 2, 59)]:
    highlight(x, y, size, (value - 1, value, value + 2))

# Pale center, honey at the edges and copper where the water catches the fire.
for x, y, size, color in [
    (1056, 619, 4, (132, 80, 41)), (1064, 619, 4, (211, 137, 71)),
    (1073, 612, 3, (154, 80, 31)), (1072, 619, 5, (255, 244, 222)),
    (1080, 619, 4, (248, 183, 103)), (1088, 619, 4, (194, 104, 42)),
    (1075, 627, 4, (238, 137, 53)), (1067, 627, 4, (187, 89, 27)),
    (1080, 635, 3, (153, 64, 21)), (1064, 635, 3, (151, 72, 24)),
    (1075, 643, 3, (168, 69, 20)), (1064, 651, 2, (104, 46, 18)),
    (1075, 659, 2, (74, 36, 13)), (1072, 673, 2, (54, 27, 12)),
]:
    highlight(x, y, size, color)

# Scattered low reflections ahead of the breakers. Leave long areas undisturbed.
for _ in range(47):
    x, y = int(RNG.uniform(28, 1530)), int(678 + RNG.beta(1.2, 3.8) * 198)
    light = float(RNG.uniform(2, 12) * (1 - (y - 678) / 250))
    tile(x, y, int(RNG.integers(1, 4)), light, (.97, 1, 1.029))

out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name('dawn.png')
Image.fromarray(np.clip(np.rint(rgb), 0, 255).astype('uint8')).save(out, optimize=True)
