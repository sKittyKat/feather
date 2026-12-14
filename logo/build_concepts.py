"""Builds the three Feather logo concepts as clean black SVGs (viewBox 0 0 256 256).

A: Split vane    - an asymmetric feather from two circular arcs, one split per side.
B: Plume F       - an F whose arms are feather barbs and whose stem ends in a quill point.
C: Pointer       - the mouse pointer drawn as a feather; the pointer's tail is the quill.
"""
import math
from pathlib import Path

OUT = Path(__file__).parent / "concepts"
OUT.mkdir(exist_ok=True)


def f(v):
    return f"{v:.2f}".rstrip("0").rstrip(".")


def pts(points):
    return " ".join(f"{f(x)} {f(y)}" for x, y in points)


def svg(paths, title):
    body = "\n  ".join(f'<path d="{d}"{extra}/>' for d, extra in paths)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" role="img" aria-label="{title}">\n'
            f"  <title>{title}</title>\n  {body}\n</svg>\n")


def rotate(p, deg, c=(0.0, 0.0)):
    a = math.radians(deg)
    x, y = p[0] - c[0], p[1] - c[1]
    return (c[0] + x * math.cos(a) - y * math.sin(a), c[1] + x * math.sin(a) + y * math.cos(a))


def arc_points(center, r, a0, a1, n):
    return [(center[0] + r * math.cos(a0 + (a1 - a0) * i / n), center[1] + r * math.sin(a0 + (a1 - a0) * i / n)) for i in range(n + 1)]


def fit(polys, box=200.0, cy=126.0):
    """Scale and move a set of polygons so their bounding box is centred (optically a bit high)."""
    xs = [x for p in polys for x, _ in p]
    ys = [y for p in polys for _, y in p]
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    s = box / max(w, h)
    mx, my = (max(xs) + min(xs)) / 2, (max(ys) + min(ys)) / 2
    return [[(128 + (x - mx) * s, cy + (y - my) * s) for x, y in p] for p in polys]


def poly_d(p):
    return "M" + " L".join(f"{f(x)} {f(y)}" for x, y in p) + " Z"


# ---------- A: split vane ----------
def concept_a():
    top, bot = (0.0, -96.0), (0.0, 80.0)
    c = (bot[1] - top[1]) / 2
    my = (top[1] + bot[1]) / 2

    def vane(sag, side, notch):
        r = (c * c + sag * sag) / (2 * sag)
        cx = -side * (r - sag)
        a_top = math.atan2(top[1] - my, top[0] - cx)
        a_bot = math.atan2(bot[1] - my, bot[0] - cx)
        if side > 0 and a_bot < a_top:
            a_bot += 2 * math.pi
        if side < 0 and a_bot > a_top:
            a_bot -= 2 * math.pi
        line = arc_points((cx, my), r, a_top, a_bot, 120)  # top -> bottom along the outer edge
        y1, y2, apex = notch
        i1 = min(range(len(line)), key=lambda i: abs(line[i][1] - y1))
        i2 = min(range(len(line)), key=lambda i: abs(line[i][1] - y2))
        return line[: i1 + 1] + [apex] + line[i2:]

    right = vane(46.0, 1, (-34.0, -21.0, (11.0, 8.0)))
    left = vane(30.0, -1, (4.0, 15.0, (-9.0, 40.0)))
    outline = right + list(reversed(left))[1:-1]
    # the shaft: a thin slit inside the vane; the quill: a stem out of the bottom tip
    slit = [(-3.5, -62.0), (3.5, -62.0), (3.5, 64.0), (-3.5, 64.0)]
    stem = [(-4.5, 76.0), (4.5, 76.0), (4.5, 114.0), (0.0, 118.0), (-4.5, 114.0)]
    polys = [[rotate(p, 38) for p in poly] for poly in (outline, slit, stem)]
    o, s, st = fit(polys, box=196)
    d = poly_d(o) + " " + poly_d(list(reversed(s))) + " " + poly_d(st)
    return svg([(d, ' fill-rule="evenodd"')], "Feather concept A: split vane")


# ---------- B: plume F ----------
def quad(p0, c, p1, n=40):
    return [((1 - t) ** 2 * p0[0] + 2 * (1 - t) * t * c[0] + t * t * p1[0],
             (1 - t) ** 2 * p0[1] + 2 * (1 - t) * t * c[1] + t * t * p1[1]) for t in (i / n for i in range(n + 1))]


def concept_b():
    x0, x1 = 70.0, 100.0  # stem
    stem = [(x0, 58.0)] + arc_points((85.0, 58.0), 15.0, math.pi, 2 * math.pi, 20) + [(x1, 196.0), (85.0, 234.0), (x0, 196.0)]
    top_arm = quad((x1 - 4, 46.0), (152.0, 30.0), (210.0, 30.0)) + quad((210.0, 30.0), (160.0, 66.0), (x1 - 4, 84.0))[1:]
    mid_arm = quad((x1 - 4, 114.0), (146.0, 102.0), (182.0, 98.0)) + quad((182.0, 98.0), (148.0, 128.0), (x1 - 4, 146.0))[1:]
    polys = fit([stem, top_arm, mid_arm], box=200)
    d = " ".join(poly_d(p) for p in polys)
    return svg([(d, "")], "Feather concept B: plume F")


# ---------- C: pointer feather ----------
def concept_c():
    T, L, N = (72.0, 30.0), (72.0, 198.0), (114.0, 160.0)
    TA, TB, M, O = (145.5, 229.5), (171.75, 219.0), (141.3, 151.8), (192.75, 150.75)
    mid = ((O[0] + T[0]) / 2, (O[1] + T[1]) / 2)
    n = (math.sqrt(0.5), -math.sqrt(0.5))
    ctrl = (mid[0] + 44 * n[0], mid[1] + 44 * n[1])
    edge = quad(O, ctrl, T, 120)  # outer feather edge, from the corner up to the tip

    def notch(line, t, width=0.03, depth=34.0, back=12.0):
        i0, i1 = int((t - width / 2) * 120), int((t + width / 2) * 120)
        px, py = line[int(t * 120)]
        tx, ty = line[i1][0] - line[i0][0], line[i1][1] - line[i0][1]
        tl = math.hypot(tx, ty)
        tx, ty = tx / tl, ty / tl
        apex = (px - n[0] * depth - tx * back, py - n[1] * depth - ty * back)
        return i0, apex, i1

    a0, ap1, a1 = notch(edge, 0.36)
    b0, ap2, b1 = notch(edge, 0.64)
    outer = edge[: a0 + 1] + [ap1] + edge[a1: b0 + 1] + [ap2] + edge[b1:]
    shape = [O] + outer[1:] + [L, N, TA, TB, M]
    polys = fit([shape], box=200, cy=128)
    return svg([(poly_d(polys[0]), "")], "Feather concept C: pointer feather")


# ---------- second pass ----------
def concept_a2():
    """One split only (on the wide vane), cleaner tip, no spike."""
    top, bot = (0.0, -96.0), (0.0, 80.0)
    c = (bot[1] - top[1]) / 2
    my = (top[1] + bot[1]) / 2

    def vane(sag, side):
        r = (c * c + sag * sag) / (2 * sag)
        cx = -side * (r - sag)
        a_top = math.atan2(top[1] - my, top[0] - cx)
        a_bot = math.atan2(bot[1] - my, bot[0] - cx)
        if side > 0 and a_bot < a_top:
            a_bot += 2 * math.pi
        if side < 0 and a_bot > a_top:
            a_bot -= 2 * math.pi
        return arc_points((cx, my), r, a_top, a_bot, 120)

    right = vane(46.0, 1)
    i1 = min(range(len(right)), key=lambda i: abs(right[i][1] + 30.0))
    i2 = min(range(len(right)), key=lambda i: abs(right[i][1] + 20.0))
    right = right[: i1 + 1] + [(9.0, 6.0)] + right[i2:]
    left = vane(28.0, -1)
    outline = right + list(reversed(left))[1:-1]
    slit = [(-3.5, -60.0), (3.5, -60.0), (3.5, 62.0), (-3.5, 62.0)]
    stem = [(-4.5, 76.0), (4.5, 76.0), (4.5, 114.0), (0.0, 118.0), (-4.5, 114.0)]
    polys = [[rotate(p, 38) for p in poly] for poly in (outline, slit, stem)]
    o, sl, st = fit(polys, box=196)
    d = poly_d(o) + " " + poly_d(list(reversed(sl))) + " " + poly_d(st)
    return svg([(d, ' fill-rule="evenodd"')], "Feather concept A: split vane")


def concept_b2():
    """One outline: square top-left corner, arms sweep out of the stem like barbs."""
    x0, x1 = 70.0, 100.0
    out = [(85.0, 234.0), (x0, 198.0), (x0, 46.0)]
    out += quad((x0, 46.0), (140.0, 30.0), (214.0, 26.0))[1:]          # top arm, upper edge
    out += quad((214.0, 26.0), (156.0, 62.0), (x1, 82.0))[1:]          # top arm, lower edge
    out += [(x1, 112.0)]
    out += quad((x1, 112.0), (146.0, 102.0), (186.0, 96.0))[1:]        # middle arm, upper edge
    out += quad((186.0, 96.0), (148.0, 126.0), (x1, 144.0))[1:]        # middle arm, lower edge
    out += [(x1, 198.0)]
    polys = fit([out], box=200)
    return svg([(poly_d(polys[0]), "")], "Feather concept B: plume F")


def concept_c2():
    """Flatter feather edge, two thin barb slits angled toward the tip, slimmer tail."""
    T, L, N = (72.0, 30.0), (72.0, 198.0), (112.0, 162.0)
    TA, TB, M, O = (140.0, 226.0), (162.0, 217.0), (136.0, 153.0), (190.0, 152.0)
    mid = ((O[0] + T[0]) / 2, (O[1] + T[1]) / 2)
    n = (math.sqrt(0.5), -math.sqrt(0.5))
    ctrl = (mid[0] + 30 * n[0], mid[1] + 30 * n[1])
    edge = quad(O, ctrl, T, 120)

    def slit(t, depth, back):
        i0, i1 = int((t - 0.012) * 120), int((t + 0.012) * 120)
        px, py = edge[int(t * 120)]
        tx, ty = edge[i1][0] - edge[i0][0], edge[i1][1] - edge[i0][1]
        tl = math.hypot(tx, ty)
        tx, ty = tx / tl, ty / tl
        # the slit runs in from the edge and back toward the corner, like the gap between two barbs
        return i0, (px - n[0] * depth - tx * back, py - n[1] * depth - ty * back), i1

    a0, ap1, a1 = slit(0.34, 30.0, 26.0)
    b0, ap2, b1 = slit(0.62, 24.0, 22.0)
    outer = edge[: a0 + 1] + [ap1] + edge[a1: b0 + 1] + [ap2] + edge[b1:]
    shape = [O] + outer[1:] + [L, N, TA, TB, M]
    polys = fit([shape], box=200, cy=128)
    return svg([(poly_d(polys[0]), "")], "Feather concept C: pointer feather")


for name, fn in (("a-split-vane", concept_a), ("b-plume-f", concept_b), ("c-pointer", concept_c),
                 ("a-split-vane-v2", concept_a2), ("b-plume-f-v2", concept_b2), ("c-pointer-v2", concept_c2)):
    (OUT / f"{name}.svg").write_text(fn(), encoding="utf-8")
    print("wrote", OUT / f"{name}.svg")
