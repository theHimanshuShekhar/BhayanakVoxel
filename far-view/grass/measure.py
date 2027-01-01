"""Colour and grain of open grass, by distance.

measure.py --gbuf FILE name=picture.png ...   (first picture picks nothing: the gbuf does)
Tiles of 16 px. A tile counts when all of it is ground of one distance band and no
picture shows an object in it (tree, bush, shadow edge).
Grain: standard deviation of luma (0..255) minus a box blur of radius r.
"""
import struct, subprocess, sys

W, H, T = 960, 1440, 16
BANDS = [(100, 150), (150, 250), (250, 400), (400, 900)]


def load(path):
    raw = subprocess.run(["magick", path, "-depth", "8", "rgb:-"], capture_output=True, check=True).stdout
    assert len(raw) == W * H * 3, path
    return raw


def gbuf(path):
    with open(path, "rb") as f:
        w, h = struct.unpack("<II", f.read(8))
        depth = struct.unpack("<%df" % (w * h), f.read(4 * w * h))
        albedo = f.read(4 * w * h)
    return w, h, depth, albedo


def luma_of(rgb):
    return [0.2126 * rgb[i] + 0.7152 * rgb[i + 1] + 0.0722 * rgb[i + 2] for i in range(0, len(rgb), 3)]


def integral(v):
    s = [0.0] * ((W + 1) * (H + 1))
    for y in range(H):
        row = 0.0
        for x in range(W):
            row += v[y * W + x]
            s[(y + 1) * (W + 1) + x + 1] = s[y * (W + 1) + x + 1] + row
    return s


def box(s, x, y, r):
    x0, x1 = max(x - r, 0), min(x + r + 1, W)
    y0, y1 = max(y - r, 0), min(y + r + 1, H)
    k = W + 1
    return (s[y1 * k + x1] - s[y0 * k + x1] - s[y1 * k + x0] + s[y0 * k + x0]) / ((x1 - x0) * (y1 - y0))


def median(v):
    v = sorted(v)
    return v[len(v) // 2] if v else float("nan")


def main():
    args = sys.argv[1:]
    assert args[0] == "--gbuf"
    gw, gh, depth, albedo = gbuf(args[1])
    pictures = [a.split("=", 1) for a in args[2:]]
    data = [(n, load(p)) for n, p in pictures]
    lumas = [luma_of(d) for _, d in data]
    sums = [integral(l) for l in lumas]

    def g(x, y):
        return (y * gh // H) * gw + (x * gw // W)

    def grassy(i):
        r, gr, b = albedo[4 * i], albedo[4 * i + 1], albedo[4 * i + 2]
        # Lit grass ground and its flowers; leaves are darker, bark and bushes are redder.
        return gr >= 95 and gr > b * 1.5

    tiles = [[] for _ in BANDS]
    for ty in range(H // 2, H - T + 1, T):
        for tx in range(0, W - T + 1, T):
            px = [(x, y) for y in range(ty, ty + T) for x in range(tx, tx + T)]
            ds = [depth[g(x, y)] / 20.0 for x, y in px]
            if min(ds) < 0:
                continue
            m = median(ds)
            band = next((k for k, (a, b) in enumerate(BANDS) if a <= m < b), None)
            if band is None or max(ds) > m * 1.25 or min(ds) < m * 0.8:
                continue
            if sum(grassy(g(x, y)) for x, y in px) < 0.93 * len(px):
                continue
            ok = True
            for l in lumas:
                v = [l[y * W + x] for x, y in px]
                med = median(v)
                if sum(1 for a in v if a < med - 38) > 0.02 * len(v):
                    ok = False
                    break
            if ok:
                tiles[band].append(px)
    for (a, b), found in zip(BANDS, tiles):
        print("band %d-%d m: %d tiles" % (a, b, len(found)))
        if not found:
            continue
        print("  %-14s %6s %6s %6s %7s %8s %8s" % ("picture", "R", "G", "B", "luma", "grain3", "grain12"))
        for (name, raw), l, s in zip(data, lumas, sums):
            means = [[], [], []]
            lum, g3, g12 = [], [], []
            for px in found:
                for c in range(3):
                    means[c].append(sum(raw[3 * (y * W + x) + c] for x, y in px) / len(px))
                lum.append(sum(l[y * W + x] for x, y in px) / len(px))
                for r, out in ((3, g3), (12, g12)):
                    d = [l[y * W + x] - box(s, x, y, r) for x, y in px]
                    mu = sum(d) / len(d)
                    out.append((sum((v - mu) ** 2 for v in d) / len(d)) ** 0.5)
            mean = lambda v: sum(v) / len(v)
            print("  %-14s %6.1f %6.1f %6.1f %7.1f %8.2f %8.2f"
                  % (name, mean(means[0]), mean(means[1]), mean(means[2]), mean(lum), median(g3), median(g12)))


if __name__ == "__main__":
    main()
