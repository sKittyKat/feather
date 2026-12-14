"""Feather logo, refined "split vane" direction.

Construction (drawn upright, tip up, then turned 45 degrees clockwise):
  - two circular arcs from the tip to the base: the right vane (sag 46) is wider than the left (sag 28),
    like a real flight feather;
  - the shaft is one line: a round-ended slot inside the vane that becomes the solid round-ended quill below it;
  - one split: a parallel slot at 45 degrees to the shaft (so it is exactly horizontal in the final art)
    that runs from the edge into the shaft slot;
  - small cut (16-32 px): no shaft slot, a wider split, a heavier and shorter quill.
Every curve is a true arc, so the path stays short.
"""
import math
from pathlib import Path

HERE = Path(__file__).parent
TIP, BASE = (0.0, -100.0), (0.0, 80.0)
ANGLE = 45.0
BLUE = "#0071e3"


def circle(sag, side):
    """Circle through TIP and BASE bulging to `side` (+1 right, -1 left) by `sag`."""
    c = (BASE[1] - TIP[1]) / 2
    r = (c * c + sag * sag) / (2 * sag)
    return (-side * (r - sag), (TIP[1] + BASE[1]) / 2), r


RIGHT = circle(46.0, 1)
LEFT = circle(28.0, -1)


def y_at_x(circ, x, lower=True):
    (cx, cy), r = circ
    d = math.sqrt(r * r - (x - cx) ** 2)
    return cy + d if lower else cy - d


def hit(circ, p, d):
    """First point where the ray p + t*d (t > 0) meets the circle."""
    (cx, cy), r = circ
    fx, fy = p[0] - cx, p[1] - cy
    a = d[0] ** 2 + d[1] ** 2
    b = 2 * (fx * d[0] + fy * d[1])
    c = fx * fx + fy * fy - r * r
    t = (-b + math.sqrt(b * b - 4 * a * c)) / (2 * a)
    return (p[0] + t * d[0], p[1] + t * d[1])


def outline(small):
    """Segments of the single closed contour: ('M', p) ('L', p) ('A', r, large, sweep, p)."""
    stem = 8.0 if small else 5.0         # quill half-width
    stem_end = 108.0 if small else 115.0  # centre of the quill's round end
    up = (1.0, -1.0)                      # split direction: 45 degrees to the shaft
    rr, rl = RIGHT[1], LEFT[1]
    seg = [("M", TIP)]
    if small:
        # split: a slot whose inner end is a round cap on the shaft line
        h, k = 7.0, math.sqrt(0.5)          # slot half-width; the cap sits just left of the shaft line
        c = (-2.0, -6.0)
        a1, a2 = (c[0] - h * k, c[1] - h * k), (c[0] + h * k, c[1] + h * k)
        u, l = hit(RIGHT, a1, up), hit(RIGHT, a2, up)
        seg += [("A", rr, 0, 1, u), ("L", a1), ("A", h, 0, 0, a2), ("L", l)]
    else:
        slot = 4.0                         # shaft slot half-width
        top, bot = -58.0, 56.0             # centres of the slot's round ends
        j1, j2 = (slot, -5.0), (slot, 6.31)  # where the split meets the slot (same 8-unit width as the slot)
        u, l = hit(RIGHT, j1, up), hit(RIGHT, j2, up)
        seg += [("A", rr, 0, 1, u), ("L", j1), ("L", (slot, top)), ("A", slot, 0, 0, (-slot, top)),
                ("L", (-slot, bot)), ("A", slot, 0, 0, (slot, bot)), ("L", j2), ("L", l)]
    sr = (stem, y_at_x(RIGHT, stem))
    sl = (-stem, y_at_x(LEFT, -stem))
    seg += [("A", rr, 0, 1, sr), ("L", (stem, stem_end)), ("A", stem, 0, 1, (-stem, stem_end)),
            ("L", sl), ("A", rl, 0, 1, TIP)]
    return seg


def rot(p):
    a = math.radians(ANGLE)
    return (p[0] * math.cos(a) - p[1] * math.sin(a), p[0] * math.sin(a) + p[1] * math.cos(a))


def bbox(seg):
    pts = []
    for s in seg:
        if s[0] in "ML":
            pts.append(s[1])
    # sample the two big arcs for the true extent
    for circ, a0, a1 in ((RIGHT, -1.2, 1.2), (LEFT, math.pi - 1.0, math.pi + 1.0)):
        (cx, cy), r = circ
        for i in range(200):
            t = a0 + (a1 - a0) * i / 199
            p = (cx + r * math.cos(t), cy + r * math.sin(t))
            if TIP[1] <= p[1] <= BASE[1]:
                pts.append(p)
    pts = [rot(p) for p in pts]
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    return min(xs), min(ys), max(xs), max(ys)


def path_d(seg, size, cx=128.0, cy=128.0):
    x0, y0, x1, y1 = bbox(seg)
    s = size / max(x1 - x0, y1 - y0)
    mx, my = (x0 + x1) / 2, (y0 + y1) / 2

    def tr(p):
        q = rot(p)
        return f"{(cx + (q[0] - mx) * s):.2f} {(cy + (q[1] - my) * s):.2f}"

    out = []
    for kind, *rest in seg:
        if kind == "M":
            out.append("M" + tr(rest[0]))
        elif kind == "L":
            out.append("L" + tr(rest[0]))
        else:
            r, large, sweep, p = rest
            out.append(f"A{r * s:.2f} {r * s:.2f} 0 {large} {sweep} " + tr(p))
    return "".join(out) + "Z"


def doc(body, title):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" role="img" aria-label="{title}">\n'
            f"  <title>{title}</title>\n  {body}\n</svg>\n")


def write(name, body, title):
    (HERE / name).write_text(doc(body, title), encoding="utf-8")
    print("wrote", name)


full = outline(False)
small = outline(True)
# optical centre: a touch above the middle; the diagonal mark is balanced, so only 1 unit
d_full, d_small = path_d(full, 214, cy=127), path_d(small, 220, cy=127)
write("feather-symbol.svg", f'<path d="{d_full}"/>', "Feather")
write("feather-symbol-small.svg", f'<path d="{d_small}"/>', "Feather")
write("feather-symbol-blue.svg", f'<path fill="{BLUE}" d="{d_full}"/>', "Feather")
write("feather-symbol-white.svg", f'<path fill="#fff" d="{d_full}"/>', "Feather")

# app icon: rounded tile (macOS-style proportions) with the white mark at ~62 % of the tile
tile = f'<rect x="8" y="8" width="240" height="240" rx="54" fill="{BLUE}"/>'
write("feather-app-icon.svg", tile + f'\n  <path fill="#fff" d="{path_d(full, 150, cy=127)}"/>', "Feather")
tile_s = f'<rect x="0" y="0" width="256" height="256" rx="56" fill="{BLUE}"/>'
write("feather-app-icon-small.svg", tile_s + f'\n  <path fill="#fff" d="{path_d(small, 176, cy=127)}"/>', "Feather")

# the bare path data, for use inside Feather's UI (viewBox 0 0 256 256)
(HERE / "paths.txt").write_text(f"full {d_full}\nsmall {d_small}\n", encoding="utf-8")
