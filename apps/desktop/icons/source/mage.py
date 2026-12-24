"""theONEBOT crew: Sage, a small cartoon wizard, in the same ink as the ring.

blender -b --factory-startup --python mage.py -- <out> <state> [size] [samples] [0..1|all]

States: idle thinking working waiting done error asleep.
"""
import os
import re

# The ink setup is shared with the ring: everything in mascot.py up to the ring itself.
HEAD = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "mascot.py")).read().split('root = empty("root")')[0]
HEAD = re.sub(r"^FRAMES = .*$", 'FRAMES = {"idle": 96, "thinking": 72, "working": 48, "waiting": 72, "done": 60, "error": 72, "asleep": 96}[STATE]', HEAD, flags=re.M)
exec(HEAD)
from mathutils import Euler

V = Vector
CLOTH = toon("cloth", [(0.0, "#1c1650"), (0.30, "#2c2f8f"), (0.56, "#4257cf"), (0.945, "#7f9bff")], 0.15)
CLOTH_IN = flat("lining", "#17103c")
FLESH = toon("flesh", [(0.0, "#a8452f"), (0.40, "#e5855a"), (0.66, "#ffb486"), (0.95, "#ffd9b8")], 0.05)
NOSE = toon("nose", [(0.0, "#a83a34"), (0.38, "#e8705a"), (0.64, "#ff9c7c"), (0.93, "#ffe0cf")], 0.05)
HAIR = toon("hair", [(0.0, "#7d70b8"), (0.34, "#b9b0e2"), (0.56, "#f3eee6"), (0.92, "#ffffff")], 0.12)
WOOD = toon("wood", [(0.0, "#3f1c14"), (0.34, "#7a3d1f"), (0.60, "#b9692f"), (0.92, "#e9a456")], 0.14)
STONES = {
    "idle": ("#0b6b63", "#17a893", "#4be8c4", "#d5fff2"),
    "thinking": ("#43208a", "#7a45dc", "#ab7dff", "#eee2ff"),
    "working": ("#123f9c", "#2476ea", "#5cb4ff", "#e0f3ff"),
    "waiting": ("#9c1456", "#ee2f7f", "#ff7bae", "#ffe3ee"),
    "done": ("#15702e", "#2fb84c", "#7bea75", "#eaffdc"),
    "error": ("#5c0f1c", "#a81f2c", "#e0524a", "#ffb9a6"),
    "asleep": ("#2b2733", "#4a4456", "#6f687c", "#a39bb0"),
}
STONE = toon("stone", list(zip((0.0, 0.40, 0.72, 0.93), STONES[STATE])), 0.0)


def curve(pts, n):
    """Catmull-Rom through the points, n+1 samples."""
    p = [V(q) for q in pts]
    p = [2 * p[0] - p[1], *p, 2 * p[-1] - p[-2]]
    out, m = [], len(p) - 3
    for i in range(n + 1):
        u = m * i / n
        k = min(int(u), m - 1)
        f = u - k
        a, b, c, d = p[k : k + 4]
        out.append(0.5 * (2 * b + (c - a) * f + (2 * a - 5 * b + 4 * c - d) * f * f + (3 * b - 3 * c + d - a) * f ** 3))
    return out


def interp(vals, u):
    x = u * (len(vals) - 1)
    k = min(int(x), len(vals) - 2)
    f = x - k
    f = f * f * (3 - 2 * f)
    return vals[k] * (1 - f) + vals[k + 1] * f


def sweep_co(pts, radii, n, seg, squash, folds=0.0, nf=0):
    line = curve(pts, n)
    rows, side = [], V((1, 0, 0))
    for i, c in enumerate(line):
        t = (line[min(i + 1, n)] - line[max(i - 1, 0)]).normalized()
        front = side.cross(t).normalized()
        side = t.cross(front).normalized()
        r = interp(radii, i / n)
        row = []
        for j in range(seg):
            q = TAU * j / seg
            k = 1 + folds * math.sin(nf * q + 0.6) * (i / n) ** 0.5 if folds else 1
            row.append(c + side * math.cos(q) * r * k + front * math.sin(q) * r * k * squash)
        rows.append(row)
    return rows


def sweep(name, pts, radii, mat, parent, n=24, seg=24, squash=1.0, outline=0.05, keys=None, cap=True, folds=0.0, nf=0):
    rows = sweep_co(pts, radii, n, seg, squash, folds, nf)
    bm = bmesh.new()
    vs = [[bm.verts.new(c) for c in r] for r in rows]
    for a, b in zip(vs, vs[1:]):
        for j in range(seg):
            bm.faces.new((a[j], a[(j + 1) % seg], b[(j + 1) % seg], b[j]))
    if cap:
        bm.faces.new(vs[0])
        bm.faces.new(vs[-1])
    ob = add(name, bm, mat, parent, outline)
    if keys:
        ob.shape_key_add(name="Basis")
        for k, alt in keys.items():
            sk = ob.shape_key_add(name=k)
            sk.slider_min = -2
            flatco = [c for r in sweep_co(alt, radii, n, seg, squash, folds, nf) for c in r]
            for i, c in enumerate(flatco):
                sk.data[i].co = c
    return ob


def ball_(name, r, mat, parent, loc, scale=(1, 1, 1), outline=0.05, seg=32):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=seg, v_segments=seg // 2, radius=r)
    bmesh.ops.scale(bm, vec=scale, verts=bm.verts)
    ob = add(name, bm, mat, parent, outline)
    ob.location = loc
    return ob


root = empty("root")
body = empty("body", root)

# --- Robe: a bell, wider at the hem, with folds ---------------------------------
sweep("robe", [(0, 0.10, 0), (0, -0.30, 0), (0, -0.78, 0), (0, -1.22, 0.0)], [0.34, 0.56, 0.72, 0.96], CLOTH, body, n=26, seg=72, squash=0.72, outline=0.06, folds=0.045, nf=9)
hem = [(0.955 * math.cos(a) * (1 + 0.045 * math.sin(9 * a + 0.6)), -1.17, 0.70 * math.sin(a) * (1 + 0.045 * math.sin(9 * a + 0.6))) for a in (TAU * i / 96 for i in range(96))]
tube("hem", [V(p) for p in hem], [0.052] * 96, GOLD, body, closed=True, outline=0.035)
for sx in (-1, 1):  # boots under the hem
    ball_("boot", 0.22, WOOD, body, (0.33 * sx, -1.27, 0.55), (1.0, 0.62, 1.35), 0.05)

# --- Head ----------------------------------------------------------------------
head = empty("head", body, (0, 0.10, 0.10))
ball_("face", 0.50, FLESH, head, (0, 0.12, 0.04), (1.0, 0.92, 0.86), 0.05)
for sx in (-1, 1):
    ball_("ear", 0.17, FLESH, head, (0.52 * sx, 0.10, 0.0), (0.75, 1.0, 0.5), 0.045)

# --- Beard: a mass cut in big locks, long in the middle -------------------------
beard = empty("beard", head, (0, 0.0, 0.30))
LOCKS = [  # root, middle, tip, width, depth order
    ((-0.45, 0.10, -0.04), (-0.62, -0.24, 0.04), (-0.56, -0.56, 0.10), 0.18, 0.00),
    ((0.45, 0.10, -0.04), (0.62, -0.24, 0.04), (0.60, -0.54, 0.10), 0.18, 0.00),
    ((-0.25, 0.00, 0.10), (-0.37, -0.42, 0.22), (-0.30, -0.84, 0.24), 0.21, 0.06),
    ((0.25, 0.00, 0.10), (0.38, -0.42, 0.22), (0.38, -0.80, 0.24), 0.21, 0.06),
    ((0.00, -0.14, 0.06), (-0.02, -0.55, 0.34), (0.14, -1.10, 0.34), 0.25, 0.17),
]
LOCK_OBS = []
for i, (a, b, c, w, z) in enumerate(LOCKS):
    a, b, c = (V(p) + V((0, 0, z)) for p in (a, b, c))
    mid = (a + b) / 2 + V((0.02, 0, 0.03))
    sway = [a, mid + V((0.03, 0, 0)), b + V((0.10, 0.02, 0)), c + V((0.24, 0.06, 0))]
    LOCK_OBS.append(sweep("lock", [a, mid, b, c], [w * 0.75, w * 1.05, w, w * 0.66, 0.012], HAIR, beard, n=22, seg=20, squash=0.62, outline=0.062, keys={"sway": sway}))
# Moustache: two swooshes that hold the nose.
whisk = empty("whisk", head, (0, 0.0, 0.66))
for sx in (-1, 1):
    sweep("whisker", [(0.015 * sx, 0.0, 0.06), (0.19 * sx, -0.115, 0.10), (0.44 * sx, -0.115, 0.02), (0.66 * sx, 0.035, -0.10), (0.72 * sx, 0.19, -0.16)], [0.070, 0.135, 0.125, 0.070, 0.010], HAIR, whisk, n=30, seg=18, squash=0.75, outline=0.060)
ball_("nose", 0.195, NOSE, head, (0.0, 0.115, 0.72), (1.0, 0.86, 1.0), 0.05)

# --- Eyes: under the brim, with lids that work ----------------------------------
EYES, WHITES = [], []
for sx in (-1, 1):
    e = empty("eye", head, (0.225 * sx, 0.255, 0.43))
    e.rotation_euler = (rad(-4), rad(9 * sx), 0)
    WHITES.append(ball_("white", 0.165, flat("eyewhite", "#fffaf0"), e, (0, 0, 0), (0.92, 1.12, 0.5), 0.034))
    look = empty("look", e, (0, 0, 0.0))
    ball_("pupil", 0.082, INK_M, look, (0.0, 0.0, 0.072), (0.9, 1.18, 0.2), 0)
    ball_("glint", 0.026, WHITE, look, (-0.026, 0.040, 0.092), (1, 1, 0.3), 0)
    lid = empty("lid", e)
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=28, v_segments=20, radius=0.188)
    bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(0, 0, 0), plane_no=(0, -1, 0), clear_outer=True)
    bmesh.ops.scale(bm, vec=(0.94, 1.12, 0.78), verts=bm.verts)
    add("lidskin", bm, flat("lid", "#e58a62"), lid, 0.026)
    lash = [V((0.166 * math.cos(a), -0.004, 0.139 * math.sin(a))) for a in (rad(4 + 172 * i / 20) for i in range(21))]
    tube("lash", lash, [0.012 + 0.010 * math.sin(math.pi * i / 20) for i in range(21)], INK_M, lid)
    brow = empty("brow", head, (0.250 * sx, 0.470, 0.52))
    sweep("browhair", [(-0.15 * sx, 0.0, 0.05), (0.0, 0.055, 0.07), (0.17 * sx, 0.02, 0.02), (0.33 * sx, -0.10, -0.08)], [0.040, 0.078, 0.072, 0.008], HAIR, brow, n=16, seg=14, squash=0.8, outline=0.036)
    EYES.append((look, lid, brow, sx))

MOUTH = empty("mouth", head, (0.03, -0.215, 0.90))
ball_("mouthhole", 0.150, flat("mouthfill", "#7a1420"), MOUTH, (0, 0, 0), (1.15, 0.80, 0.30), 0.040)
ball_("tongue", 0.085, flat("tonguefill", "#ff7a6e"), MOUTH, (0.0, -0.052, 0.036), (1.25, 0.62, 0.20), 0)
SMILES = []
for look, lid, brow, sx in EYES:
    e = look.parent
    arc = empty("smile", e, (0, -0.045, 0.165))
    tube("smileline", [V((0.150 * math.cos(a), 0.135 * math.sin(a), 0)) for a in (rad(8 + 164 * i / 20) for i in range(21))], [0.016 + 0.020 * math.sin(math.pi * i / 20) for i in range(21)], INK_M, arc)
    SMILES.append(arc)

# --- Hat -----------------------------------------------------------------------
hat = empty("hat", head, (0, 0.555, 0.02))
hat.rotation_euler = (rad(-5), 0, rad(5))
bm = bmesh.new()
SEG, RING = 96, [(0.30, 0.050), (0.55, 0.015), (0.80, -0.030), (0.985, -0.035), (1.00, -0.075), (0.80, -0.085), (0.55, -0.055), (0.30, -0.02)]
rows = []
for i in range(SEG):
    a = TAU * i / SEG
    # The brim droops at the sides and lifts a little over the face.
    lift = -0.17 * math.cos(a) ** 2 + 0.055 * math.sin(a) + 0.030 * math.sin(3 * a + 0.8)
    rows.append([bm.verts.new((r * 1.00 * math.cos(a) * (1 + 0.02 * math.sin(5 * a)), h + lift * r * r, r * 0.80 * math.sin(a))) for r, h in RING])
for i in range(SEG):
    p, q = rows[i], rows[(i + 1) % SEG]
    for j in range(len(RING)):
        k = (j + 1) % len(RING)
        bm.faces.new((p[j], q[j], q[k], p[k]))
add("brim", bm, CLOTH, hat, 0.06)
SPINE = [(0, -0.02, 0), (-0.03, 0.34, 0.0), (0.02, 0.68, 0.0), (0.27, 0.93, 0.03), (0.62, 0.90, 0.08), (0.80, 0.60, 0.12)]
FLOP = [(0, -0.02, 0), (0.01, 0.33, 0.0), (0.12, 0.62, 0.0), (0.40, 0.80, 0.05), (0.68, 0.70, 0.10), (0.78, 0.42, 0.14)]
PERK = [(0, -0.02, 0), (0.0, 0.36, 0.0), (0.03, 0.74, 0.0), (0.15, 1.09, 0.02), (0.40, 1.29, 0.05), (0.68, 1.25, 0.08)]
cone = sweep("cone", SPINE, [0.60, 0.46, 0.345, 0.250, 0.150, 0.018], CLOTH, hat, n=44, seg=40, squash=0.86, outline=0.06, keys={"flop": FLOP, "perk": PERK})


def creases(y, a0, a1, r, z):
    pts = [V((r * math.cos(rad(a0 + (a1 - a0) * i / 16)), y + 0.05 * math.sin(math.pi * i / 16), z * math.sin(rad(a0 + (a1 - a0) * i / 16)))) for i in range(17)]
    tube("crease", pts, [max(0.003, 0.014 * math.sin(math.pi * (0.04 + 0.92 * i / 16)) ** 0.7) for i in range(17)], INK_M, hat, squash=0.5)


creases(0.44, 12, 74, 0.435, 0.40)
creases(0.55, 96, 128, 0.40, 0.37)
creases(0.76, 18, 60, 0.375, 0.34)
PATCH = flat("patch", "#e8b04a")


def on_cone(x, y, lift=0.0):
    """A point on the front of the hat cone for a flat drawing."""
    w = 0.60 - 0.36 * y
    return V((x - 0.02, y, 0.86 * math.sqrt(max(0.0, w * w - x * x)) + 0.02 + lift))


def decal(name, pts, mat, line):
    bm = bmesh.new()
    c = bm.verts.new(on_cone(sum(p[0] for p in pts) / len(pts), sum(p[1] for p in pts) / len(pts), 0.035))
    vs = [bm.verts.new(on_cone(x, y, 0.030)) for x, y in pts]
    for i in range(len(vs)):
        bm.faces.new((c, vs[i], vs[(i + 1) % len(vs)]))
    add(name, bm, mat, hat)
    n = len(pts)
    edge = [on_cone(*(pts[i // 4 % n][k] + (pts[(i // 4 + 1) % n][k] - pts[i // 4 % n][k]) * (i % 4) / 4 for k in (0, 1)), 0.036) for i in range(4 * n)]
    tube(name + " line", edge, [line] * len(edge), INK_M, hat, closed=True, squash=0.5)


def star(x, y, r, turn0):
    return [(x + q * math.cos(a), y + q * math.sin(a)) for k in range(10) for q, a in ((r if k % 2 == 0 else 0.46 * r, turn0 + math.pi / 2 + TAU * k / 10),)]


decal("star", star(-0.17, 0.50, 0.105, 0.25), PATCH, 0.012)
decal("star", star(0.16, 0.37, 0.058, -0.2), PATCH, 0.009)
decal("star", star(0.06, 0.73, 0.050, 0.1), PATCH, 0.009)
band_pts = [V((0.565 * math.cos(a), 0.115 + 0.018 * math.sin(2 * a), 0.495 * math.sin(a))) for a in (TAU * i / 72 for i in range(72))]
tube("hatband", band_pts, [0.082] * 72, GOLD, hat, closed=True, squash=0.55, outline=0.04)
buckle = empty("buckle", hat, (0.03, 0.125, 0.53))
buckle.rotation_euler = (rad(-6), 0, 0)
tube("buckle", [V((0.145 * math.cos(a), 0.145 * math.sin(a), 0)) for a in (TAU * i / 40 for i in range(40))], [0.044] * 40, GOLD, buckle, closed=True, outline=0.034)
ball_("bucklestone", 0.105, STONE, buckle, (0, 0, 0.01), (1, 1, 0.6), 0.02)

# --- Staff: gnarled wood, and a ring that holds the stone --------------------------
SH_R, SH_L = V((-0.30, -0.10, 0.06)), V((0.30, -0.10, 0.06))
arm_r = empty("arm_r", body, SH_R)
hand_r = empty("hand_r", arm_r, V((-0.86, -0.42, 0.42)) - SH_R)
staff = empty("staff", hand_r)
sweep("wood", [(0.02, -0.86, 0), (-0.02, -0.40, 0.01), (0.025, 0.05, 0), (-0.02, 0.45, 0.0), (0.01, 0.86, 0)], [0.060, 0.072, 0.060, 0.074, 0.070, 0.088], WOOD, staff, n=36, seg=16, outline=0.05)
crown = empty("crown", staff, (0.01, 1.13, 0))
tube("staffring", [V((0.235 * math.cos(a), 0.235 * math.sin(a), 0)) for a in (TAU * i / 56 for i in range(56))], [0.070 + 0.012 * math.cos(TAU * i / 56 + 1.6) for i in range(56)], GOLD, crown, closed=True, outline=0.045)
gem = add("gem", (lambda b: b)(bmesh.new()), STONE, crown, 0)
bpy.data.objects.remove(gem)
bm = bmesh.new()
rings = [[bm.verts.new((r * math.cos(a), h, r * math.sin(a))) for a in (TAU / 12 + TAU * i / 6 for i in range(6))] for r, h in ((0.02, -0.165), (0.112, -0.03), (0.112, 0.045), (0.02, 0.165))]
for a, b in zip(rings, rings[1:]):
    for i in range(6):
        bm.faces.new((a[i], a[(i + 1) % 6], b[(i + 1) % 6], b[i]))
bm.faces.new(rings[0])
bm.faces.new(rings[-1])
gem = add("gem", bm, STONE, crown, 0.036)
for f in gem.data.polygons:
    f.use_smooth = False

# --- Arms: wide sleeves, mitten hands -----------------------------------------------
def fist(parent, sx):
    ball_("palm", 0.135, FLESH, parent, (0, 0, 0.02), (1.0, 0.95, 0.9), 0.045)
    for k in range(3):
        ball_("finger", 0.058, FLESH, parent, (0.055 * sx, 0.075 - 0.075 * k, 0.115), (1.45, 0.72, 0.9), 0.03, 20)


fist(hand_r, 1)
arm_l = empty("arm_l", body, SH_L)


def on(points, origin):
    return [V(p) - origin for p in points]


sweep("sleeve_r", on([(-0.30, -0.10, 0.06), (-0.56, -0.20, 0.20), (-0.72, -0.34, 0.34)], SH_R), [0.17, 0.225, 0.275], CLOTH, arm_r, n=16, seg=28, squash=0.85, outline=0.055)
sweep("cuff_r", on([(-0.695, -0.320, 0.315), (-0.735, -0.352, 0.352)], SH_R), [0.272, 0.285], GOLD, arm_r, n=4, seg=28, squash=0.85, outline=0.035)
hand_l = empty("hand_l", arm_l, V((0.80, -0.52, 0.46)) - SH_L)
fist_l, palm_l = empty("fist_l", hand_l), empty("palm_l", hand_l)
fist(fist_l, -1)
ball_("openpalm", 0.150, FLESH, palm_l, (0, 0.02, 0.05), (1.0, 1.0, 0.55), 0.045)
for k, a in enumerate((52, 84, 114, 150)):
    d = V((math.cos(rad(a)), math.sin(rad(a)), 0))
    n = (0.225, 0.270, 0.255, 0.215)[k]
    sweep("openfinger", [d * 0.08 + V((0, 0.02, 0.05)), d * (0.6 * n + 0.04) + V((0, 0.02, 0.06)), d * (n + 0.05) + V((0, 0.02, 0.06))], [0.058, 0.062, 0.050], FLESH, palm_l, n=8, seg=14, squash=0.85, outline=0.040)
sweep("sleeve_l", on([(0.30, -0.10, 0.06), (0.54, -0.24, 0.20), (0.68, -0.42, 0.36)], SH_L), [0.17, 0.225, 0.275], CLOTH, arm_l, n=16, seg=28, squash=0.85, outline=0.055)
sweep("cuff_l", on([(0.660, -0.395, 0.335), (0.695, -0.435, 0.375)], SH_L), [0.272, 0.285], GOLD, arm_l, n=4, seg=28, squash=0.85, outline=0.035)

def spark4(name, size, mat, parent, line=0.022):
    pts = [(size * (1 if k % 2 == 0 else 0.30) * math.cos(TAU * k / 8), size * (1 if k % 2 == 0 else 0.30) * math.sin(TAU * k / 8)) for k in range(8)]
    ob = empty(name, parent)
    bm = bmesh.new()
    bm.faces.new([bm.verts.new((x, y, 0.004)) for x, y in pts])
    add(name + " fill", bm, mat, ob)
    tube(name + " line", [V((x, y, 0)) for x, y in pts], [line] * 8, INK_M, ob, closed=True, squash=0.6)
    return ob


SPARK_M = flat("sparkfill", STONES[STATE][2])
NS = {"working": 4, "thinking": 3}.get(STATE, 0)
SPARKS = [spark4("spark", 0.19, SPARK_M, crown, 0.028) for _ in range(NS)]
BURST = [spark4("burst", 0.19, flat("burstfill", "#ffd94a"), root, 0.026) for _ in range(6)] if STATE == "done" else []
BUBBLE = ball_("bubble", 0.16, flat("bubblefill", "#bfe2ff"), head, (0, 0, 0), outline=0.036) if STATE == "asleep" else None
if BUBBLE:
    ball_("shine", 0.045, WHITE, BUBBLE, (-0.055, 0.065, 0.13), (1.2, 0.8, 0.3), 0)

def sign(name, strokes, w, mat, dot=None):
    ob = empty(name, root)
    for pts in strokes:
        tube(name + " stroke", [V((x, y, 0)) for x, y in pts], [w] * len(pts), mat, ob, outline=0.045)
    if dot:
        ball_(name + " dot", w * 1.25, mat, ob, (*dot, 0), outline=0.045)
    return ob


ASK = None
if STATE == "waiting":
    hook = [(0.17 * math.cos(rad(a)), 0.20 + 0.17 * math.sin(rad(a))) for a in range(170, -50, -11)]
    ASK = sign("ask", [hook + [(0.045, 0.02), (0.0, -0.05), (0.0, -0.13)]], 0.062, flat("askfill", "#ffc93c"), (0.0, -0.33))
ZEDS = []
if STATE == "asleep":
    zed = [(-0.15, 0.15), (-0.05, 0.15), (0.05, 0.15), (0.15, 0.15), (0.05, 0.05), (-0.05, -0.05), (-0.15, -0.15), (-0.05, -0.15), (0.05, -0.15), (0.15, -0.15)]
    ZEDS = [sign("zed", [zed], 0.046, flat("zedfill", "#bfe2ff")) for _ in range(3)]

# --- Hand-drawn wobble ------------------------------------------------------------
wob = empty("wobble")
tex = bpy.data.textures.new("wobble", "CLOUDS")
tex.noise_scale = 0.5
tex.cloud_type = "COLOR"
for ob in [o for o in scene.objects if o.type == "MESH"]:
    d = ob.modifiers.new("boil", "DISPLACE")
    d.texture, d.texture_coords, d.texture_coords_object = tex, "OBJECT", wob
    d.direction, d.space, d.strength, d.mid_level = "RGB_TO_XYZ", "GLOBAL", 0.04, 0.5
    ob.modifiers.move(len(ob.modifiers) - 1, 0)


def ease(x):
    x = min(1.0, max(0.0, x))
    return x * x * (3 - 2 * x)


def bump(t, at, half):
    """0..1..0 round `at`."""
    return math.cos(min(1.0, abs(t - at) / half) * math.pi / 2) ** 2


def back(x, over=1.7):
    """Arrives past the mark and settles."""
    x = min(1.0, max(0.0, x)) - 1
    return x * x * ((over + 1) * x + over) + 1


def pose(t):
    """Everything the wizard does. Angles in degrees; t runs 0..1 and loops."""
    s, c = math.sin(TAU * t), math.cos(TAU * t)
    s2 = math.sin(2 * TAU * t)
    p = dict(sq=0.0, x=0.0, y=0.0, lean=0.0, turn=-8.0, nod=2.0, hyaw=-4.0, hroll=-2.0, gx=0.0, gy=0.0, lid=42.0, brow=7.0, browup=0.0, brow1=0.0,
             ar=(0, 0, 0), al=(0, 0, 0), staff=0.0, tip=0.0, perk=0.0, beard=0.0, haty=0.0, hatr=0.0, hatp=0.0, stone=0.0, whisk=0.0,
             hand=None, palm=0.0, wave=0.0, smile=0.0, mouth=0.0, slide=0.0, ask=0.0, crook=0.0)
    if STATE == "idle":
        blink = max(bump(t, 0.40, 0.030), bump(t, 0.47, 0.030))
        glance = ease((t - 0.58) / 0.05) * (1 - ease((t - 0.80) / 0.05))
        p.update(sq=0.030 * s, lean=2.0 * c, turn=-8 + 3 * c, hroll=-2 + 2.8 * math.sin(TAU * t - 0.6), nod=2 + 2.0 * math.sin(TAU * t - 0.9), lid=42 - 88 * blink,
                 gx=5 - 24 * glance, gy=2 + 4 * glance, hyaw=-4 - 9 * glance, browup=0.025 * glance, tip=0.28 + 0.40 * math.sin(TAU * t - 1.6), beard=0.75 * math.sin(TAU * t - 1.5),
                 al=(4 * s, 0, 5 * s), ar=(2.5 * s, 0, 0), staff=1.5 * c, stone=14 * s, whisk=0.016 * math.sin(TAU * t - 0.5))
    elif STATE == "thinking":
        # Chin in hand, head tipped over, eyes away to the corner; the fingers comb the beard.
        stroke = 0.5 - 0.5 * math.cos(2 * TAU * t)
        blink = bump(t, 0.52, 0.035)
        far = ease((t - 0.50) / 0.05) * (1 - ease((t - 0.94) / 0.05))
        p.update(sq=0.016 * s, lean=-3.5 + 1.2 * c, turn=2, hroll=13 + 2.5 * math.sin(TAU * t - 0.4), nod=-7 + 2 * s2, hyaw=9, gx=30 - 54 * far, gy=24, lid=50 - 94 * blink, brow=8, browup=0.02, brow1=0.10,
                 hand=(0.17 + 0.03 * stroke, -0.30 - 0.13 * stroke, 1.06), tip=0.10 + 0.30 * math.sin(TAU * t - 1.4), perk=0.20, beard=-0.45 + 0.80 * stroke, stone=20 * s, whisk=0.020 * s2)
    elif STATE == "working":
        # Stirs the air with the staff.
        blink = bump(t, 0.08, 0.05)
        p.update(sq=0.028 * s2, y=0.012 * abs(s2), lean=-2.5 + 2 * s, hroll=-6 + 2.5 * c, nod=0, hyaw=-13, gx=-26 + 7 * c, gy=16 + 7 * s, lid=30 - 78 * blink, brow=-4, browup=-0.012,
                 ar=(-22 + 12 * s, 0, -16 + 12 * c), al=(-18 - 14 * s, 0, 18 + 14 * c), staff=9 + 19 * c, tip=0.25 + 0.35 * math.sin(TAU * t - 1.0), perk=0.12, beard=0.5 * math.sin(TAU * t - 0.8), stone=0)
    elif STATE == "waiting":
        # Looks straight at you, waves an open hand twice, then holds it up. The question bobs.
        wave = math.sin(TAU * t * 4) * (1 - ease((t - 0.46) / 0.06))
        blink = max(bump(t, 0.62, 0.035), bump(t, 0.70, 0.035))
        plead = ease((t - 0.50) / 0.08) * (1 - ease((t - 0.92) / 0.07))
        p.update(sq=0.018 * math.sin(2 * TAU * t), lean=-3.0 + 1.5 * wave, turn=0, nod=1 + 3 * plead, hyaw=0, hroll=-7 - 5 * plead, gx=2, gy=0,
                 lid=62 - 106 * blink, brow=13, browup=0.045 + 0.03 * plead, brow1=0.03, hand=(1.17 + 0.05 * wave, 0.16 + 0.02 * abs(wave), 0.42), palm=1.0, wave=-8 - 20 * wave,
                 tip=0.10 + 0.30 * math.sin(TAU * t * 2 - 1.2), beard=0.45 * wave + 0.25 * s, ar=(2 * s, 0, 0), stone=12 * s, ask=1.0)
    elif STATE == "done":
        # Squat, leap with both arms up, the hat stays behind for a moment.
        down = ease(t / 0.14) * (1 - ease((t - 0.17) / 0.05))
        air = min(1.0, max(0.0, (t - 0.20) / 0.30))
        jump = 4 * air * (1 - air)
        land = bump(t, 0.535, 0.055)
        arms = ease((t - 0.17) / 0.07) * (1 - ease((t - 0.80) / 0.14))
        hop = 4 * min(1.0, max(0.0, (t - 0.24) / 0.33)) * (1 - min(1.0, max(0.0, (t - 0.24) / 0.33)))
        joy = ease((t - 0.18) / 0.06) * (1 - ease((t - 0.86) / 0.10))
        wag = math.sin(TAU * (t - 0.55) * 4) * ease((t - 0.56) / 0.05) * (1 - ease((t - 0.78) / 0.08))
        p.update(sq=-0.15 * down + 0.10 * jump - 0.13 * land, y=0.16 * jump, lean=3 * wag, nod=5 * down - 9 * arms, hroll=-2 + 5 * wag, lid=42 - 14 * down + 14 * jump,
                 brow=7 + 7 * arms, browup=0.05 * arms, gy=8 * arms, ar=(0, 0, -58 * arms + 6 * wag), staff=16 * arms - 8 * wag, smile=float(joy > 0.5), mouth=joy, palm=float(arms > 0.5),
                 hand=tuple(x + (y - x) * arms for x, y in zip((0.80, -0.52, 0.46), (1.16 - 0.06 * wag, 0.62 + 0.05 * wag, 0.42))), wave=-14 + 16 * wag,
                 haty=0.12 * hop + 0.05 * joy, hatp=-9 * joy, hatr=-6 * hop, tip=0.9 * jump * (air > 0.5) - 0.3 * down + 0.5 * land + 0.2 * wag, perk=0.40 * jump * (air <= 0.5) + 0.20 * arms, beard=0.9 * jump - 0.5 * land + 0.4 * wag, stone=40 * jump)
    elif STATE == "error":
        # The hat drops over his eyes; he pushes it back and gives you a look.
        drop = back((t - 0.06) / 0.10, 2.2) * (1 - ease((t - 0.56) / 0.09))
        shake = math.sin(TAU * (t - 0.24) * 7) * ease((t - 0.24) / 0.04) * (1 - ease((t - 0.42) / 0.08))
        push = ease((t - 0.46) / 0.08) * (1 - ease((t - 0.68) / 0.09))
        blink = max(bump(t, 0.74, 0.03), bump(t, 0.81, 0.03))
        p.update(sq=-0.05 * bump(t, 0.13, 0.06) + 0.008 * s, nod=5 + 3 * drop - 7 * push, hroll=-3, hyaw=-4 + 15 * shake, haty=-0.20 * drop, hatp=12 * drop - 9 * push, hatr=3 * drop,
                 lid=16 - 60 * blink, brow=-9, browup=-0.015, gx=3, gy=-2, al=(-34 * push, 0, 80 * push), tip=0.55 + 0.6 * bump(t, 0.17, 0.09) + 0.5 * shake - 0.3 * push, beard=0.8 * math.sin(TAU * (t - 0.27) * 7) * bump(t, 0.36, 0.14), stone=0, whisk=-0.02)
    elif STATE == "asleep":
        # Leans on the staff, breathes out the bubble.
        breath = 0.5 - 0.5 * c
        p.update(sq=-0.03 + 0.034 * breath, lean=-3.5, nod=14 - 4 * breath, hroll=-9 + 1.5 * breath, hyaw=-8, lid=-44, brow=4, browup=-0.07 + 0.015 * breath, tip=1.0 + 0.12 * math.sin(TAU * t - 1.0),
                 beard=0.12 * math.sin(TAU * t - 0.6), haty=-0.05, hatp=5, ar=(6, 0, 10), al=(12, 0, -8), staff=25 + 1.5 * breath, slide=-0.14, crook=1.0, whisk=0.012 * breath, bubble=0.25 + 0.95 * breath)
    return p


ARM0 = V((0.80, -0.52, 0.46)) - SH_L
BONES = [root, body, head, beard, whisk, hat, staff, crown, arm_r, arm_l, hand_l, fist_l, palm_l, MOUTH, *SMILES, *WHITES, *ZEDS] + ([ASK] if ASK else [])
for look, lid, brow, sx in EYES:
    BONES += [look, lid, brow]
BONES += SPARKS + BURST + ([BUBBLE] if BUBBLE else [])
KEYS = [cone.data.shape_keys.key_blocks[k] for k in ("flop", "perk")] + [o.data.shape_keys.key_blocks["sway"] for o in LOCK_OBS]
whisk0, hat0 = whisk.location.copy(), hat.location.copy()
BROW0 = [b.location.copy() for _, _, b, _ in EYES]


def apply(t, frame=None):
    p = pose(t)
    q = p["sq"]
    root.scale = (1 - 0.6 * q, 1 + q, 1 - 0.6 * q)
    root.location = (p["x"], p["y"] + 1.3 * q, 0)
    body.rotation_euler = (0, rad(p["turn"]), rad(p["lean"]))
    head.rotation_euler = (rad(p["nod"]), rad(p["hyaw"]), rad(p["hroll"]))
    hat.location = hat0 + V((0, p["haty"], 0.95 * max(0.0, -p["haty"])))
    hat.rotation_euler = (rad(-5 + p["hatp"]), 0, rad(5 + p["hatr"]))
    whisk.location = whisk0 + V((0, p["whisk"], 0))
    arm_r.rotation_euler = tuple(rad(a) for a in p["ar"])
    arm_l.rotation_euler = tuple(rad(a) for a in p["al"])
    if p["hand"]:
        # Points the arm at a place and stretches it to get there; the shoulder helps.
        goal = V(p["hand"])
        up = max(0.0, goal.y + 0.10)
        arm_l.location = SH_L + V((0.12 * min(1.0, up * 2), 0.22 * up, 0.10 * min(1.0, max(0.0, goal.z - 0.5) * 2)))
        aim = goal - arm_l.location
        arm_l.rotation_euler = ARM0.rotation_difference(aim).to_euler()
        k = min(1.5, max(0.9, aim.length / ARM0.length))
        arm_l.scale = (k, k, k)
        hand_l.scale = (1 / k,) * 3
    turn_back = arm_l.rotation_euler.to_matrix().inverted()
    if p["palm"] > 0.5:  # an open hand faces you
        hand_l.rotation_euler = (turn_back @ Euler((0, 0, rad(p["wave"]))).to_matrix()).to_euler()
    else:
        hand_l.rotation_euler = (0, 0, 0)
    fist_l.scale = ((0.001 if p["palm"] > 0.5 else 1.0),) * 3
    palm_l.scale = ((1.15 if p["palm"] > 0.5 else 0.001),) * 3
    MOUTH.scale = (max(0.001, p["mouth"]),) * 3
    staff.location = (0, p["slide"], 0)
    # The staff stays upright whatever the arm does, plus its own swing.
    staff.rotation_euler = (rad(-p["ar"][0]), 0, rad(-p["ar"][2] + p["staff"]))
    crown.rotation_euler = (0, rad(p["stone"]), 0)
    for (look, lid, brow, sx), b0 in zip(EYES, BROW0):
        look.rotation_euler = (rad(-p["gy"]), rad(p["gx"]), 0)
        lid.rotation_euler = (rad(-p["lid"]), 0, rad(5 * sx))
        brow.rotation_euler = (0, 0, rad(p["brow"] * sx))
        brow.scale = (1, 1, 1) if p["haty"] > -0.10 else (0.001,) * 3
        brow.location = b0 + V((0, p["browup"] + (p["brow1"] if sx > 0 else 0), 0))
        SMILES[0 if sx < 0 else 1].scale = (p["smile"] or 0.001,) * 3
        lid.scale = WHITES[0 if sx < 0 else 1].scale = ((0.001 if p["smile"] else 1.0),) * 3
        look.scale = lid.scale
    if ASK:
        k = 1.0 + 0.10 * math.sin(2 * TAU * t)
        ASK.scale = (k, k, k)
        ASK.location = (1.42, 0.98 + 0.05 * math.sin(2 * TAU * t), 0.2)
        ASK.rotation_euler = (0, 0, rad(-10 + 7 * math.sin(TAU * t * 2 - 0.7)))
    for i, ob in enumerate(ZEDS):
        u = (t + i / 3) % 1.0
        ob.location = (0.98 + 0.42 * u + 0.07 * math.sin(TAU * u * 1.5), 0.62 + 1.05 * u, 0.2)
        ob.scale = ((0.45 + 0.75 * u) * max(0.001, math.sin(math.pi * u) ** 0.35),) * 3
        ob.rotation_euler = (0, 0, rad(-12 + 22 * math.sin(TAU * u)))
    KEYS[0].value, KEYS[1].value = p["tip"], p["perk"]
    for i, k in enumerate(KEYS[2:]):
        k.value = p["beard"] * (1.0 if i == 4 else 0.7)
    for i, ob in enumerate(SPARKS):
        u = (t * (2 if STATE == "working" else 1) + i / NS) % 1.0
        a = TAU * (i * 0.382 + 0.1) + (1.4 if STATE == "working" else 0.5) * u
        d = 0.30 + 0.36 * u
        ob.location = (d * math.cos(a), d * math.sin(a) + 0.05 * u, 0.12)
        ob.scale = (max(0.001, math.sin(math.pi * u) ** 0.7 * (1.0 if STATE == "working" else 0.75)),) * 3
        ob.rotation_euler = (0, 0, 0.8 * u)
    for i, ob in enumerate(BURST):
        u = min(1.0, max(0.0, (t - 0.28 - 0.02 * (i % 3)) / 0.40))
        a = rad((158, 128, 96, 66, 38, 14)[i])
        d = 0.75 + 0.62 * (1 - (1 - u) ** 2)
        ob.location = (d * math.cos(a) * 0.98, 0.42 + d * math.sin(a), -0.3)
        ob.scale = (max(0.001, math.sin(math.pi * u) ** 0.6),) * 3
        ob.rotation_euler = (0, 0, 1.2 * u + i)
    if BUBBLE:
        b = p["bubble"]
        BUBBLE.scale = (b, b, b)
        BUBBLE.location = (0.20 + 0.12 * b, 0.02 - 0.02 * b, 0.86)
    drawing = 0 if frame is None else (frame // 3) % 3
    for w in BOIL:
        w.default_value = drawing * 0.35
    wob.location = (drawing * 1.7, drawing * 2.3, 0)
    if frame is not None:
        for w in BOIL:
            w.keyframe_insert("default_value", frame=frame)
        wob.keyframe_insert("location", frame=frame)
        for ob in BONES:
            for path in ("location", "rotation_euler", "scale"):
                ob.keyframe_insert(path, frame=frame)
        for k in KEYS:
            k.keyframe_insert("value", frame=frame)


cam = bpy.data.cameras.new("c")
cam.lens, cam.sensor_width = 100, 36
eye = link(bpy.data.objects.new("c", cam))
cam.shift_y = {"done": 0.055}.get(STATE, 0)
cam.shift_x = {"waiting": 0.05, "asleep": 0.02}.get(STATE, 0)
eye.location = (0, 0.55, 11.5)
eye.rotation_euler = (-math.atan2(0.55 - 0.22, 11.5), 0, 0)
scene.camera = eye
scene.render.engine = "CYCLES"
prefs = bpy.context.preferences.addons["cycles"].preferences
try:
    prefs.compute_device_type = "METAL"
    prefs.get_devices()
    for d in prefs.devices:
        d.use = True
    scene.cycles.device = "GPU"
except Exception as e:
    print("gpu off:", e)
scene.cycles.samples = SAMPLES
scene.cycles.use_adaptive_sampling = False
scene.cycles.use_denoising = False
scene.cycles.max_bounces = 0
scene.cycles.transparent_max_bounces = 32
scene.render.use_persistent_data = True
scene.render.film_transparent = True
scene.render.resolution_x = scene.render.resolution_y = SIZE
scene.render.fps = FPS
scene.view_settings.view_transform = "Standard"
scene.view_settings.look = "None"
scene.render.image_settings.file_format = "PNG"
scene.render.image_settings.color_mode = "RGBA"
if WHICH == "all" or "," in WHICH:
    # `all` for the loop, or a list of moments (0.1,0.3) for a contact sheet.
    os.makedirs(OUT, exist_ok=True)
    times = [f / FRAMES for f in range(FRAMES)] if WHICH == "all" else [float(x) for x in WHICH.split(",")]
    for f, t in enumerate(times):
        apply(t, f)
    scene.frame_start, scene.frame_end = 0, len(times) - 1
    scene.render.filepath = os.path.join(OUT, "f####.png")
    bpy.ops.render.render(animation=True)
else:
    apply(float(WHICH))
    scene.render.filepath = OUT
    bpy.ops.render.render(write_still=True)
print("saved", OUT)
