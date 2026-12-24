"""theONEBOT mascot: a plain gold ring, smooth all round, with one living eye.

blender -b --factory-startup --python mascot.py -- <out> <state> [size] [samples] [0..1|all] [file.blend]

States: idle thinking writing working waiting done error quota offline, and
`look`: 35 still poses (7 columns by 5 rows) for an eye that follows the pointer.
`icon` and `icon-small` are the app icon; the small one has fat lines and no hatching. `out` is a PNG for one moment
of the loop (0..1), or a folder for `all`. Flat tones and ink lines come from
the shaders, so there are no lights to tune and every frame keeps its palette.
"""
import math
import os
import sys

import bmesh
import bpy
from mathutils import Vector

argv = sys.argv[sys.argv.index("--") + 1 :]
OUT, STATE = argv[0], argv[1]
SIZE = int(argv[2]) if len(argv) > 2 else 512
SAMPLES = int(argv[3]) if len(argv) > 3 else 24
WHICH = argv[4] if len(argv) > 4 else "0"
BLEND = argv[5] if len(argv) > 5 else ""
FRAMES = {"idle": 96, "thinking": 72, "writing": 48, "working": 48, "waiting": 72, "done": 60, "error": 72, "quota": 96, "offline": 72, "look": 35, "icon": 1, "icon-small": 1}[STATE]
FPS = 24
SMALL = STATE == "icon-small"
TAU = 2 * math.pi
rad = math.radians

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
LIGHT = Vector((-0.50, 0.66, 0.56)).normalized()
INK = "#2b1226"


def srgb(h):
    c = [int(h[i : i + 2], 16) / 255 for i in (1, 3, 5)]
    return tuple(x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c) + (1.0,)


def nodes(name):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    nt.links.new(em.outputs[0], out.inputs[0])
    return m, nt, em, out


def steps(nt, stops):
    """A ramp with hard edges: [(from, colour), ...]."""
    n = nt.nodes.new("ShaderNodeValToRGB")
    n.color_ramp.interpolation = "CONSTANT"
    els = n.color_ramp.elements
    while len(els) < len(stops):
        els.new(0.5)
    for el, (p, _) in zip(els, stops):
        el.position = p
    for el, (_, c) in zip(els, stops):
        el.color = srgb(c)
    return n


def flat(name, color):
    m, _, em, _ = nodes(name)
    em.inputs[0].default_value = srgb(color)
    return m


BOIL = []


def toon(name, stops, hatch=0.07, waver=0.11):
    hatch = 0 if SMALL else hatch
    m, nt, em, _ = nodes(name)
    geo = nt.nodes.new("ShaderNodeNewGeometry")
    dot = nt.nodes.new("ShaderNodeVectorMath")
    dot.operation = "DOT_PRODUCT"
    dot.inputs[1].default_value = LIGHT
    nt.links.new(geo.outputs["Normal"], dot.inputs[0])
    half = nt.nodes.new("ShaderNodeMath")
    half.operation = "MULTIPLY_ADD"
    half.inputs[1].default_value = half.inputs[2].default_value = 0.5
    nt.links.new(dot.outputs["Value"], half.inputs[0])
    # A brush does not cut clean edges: noise bends the border between tones.
    obj = nt.nodes.new("ShaderNodeTexCoord")
    noise = nt.nodes.new("ShaderNodeTexNoise")
    noise.noise_dimensions = "4D"
    noise.inputs["Scale"].default_value = 3.2
    noise.inputs["Detail"].default_value = 3.0
    nt.links.new(obj.outputs["Object"], noise.inputs["Vector"])
    BOIL.append(noise.inputs["W"])

    def m2(op, a, b):
        n = nt.nodes.new("ShaderNodeMath")
        n.operation = op
        for i, v in enumerate((a, b)):
            if isinstance(v, (int, float)):
                n.inputs[i].default_value = v
            else:
                nt.links.new(v, n.inputs[i])
        return n.outputs[0]

    lit = m2("ADD", half.outputs[0], m2("MULTIPLY", m2("SUBTRACT", noise.outputs[0], 0.5), waver))
    # Pen strokes carry the shadow a little way into the light.
    win = nt.nodes.new("ShaderNodeSeparateXYZ")
    nt.links.new(obj.outputs["Window"], win.inputs[0])
    diag = m2("ADD", m2("MULTIPLY", win.outputs["X"], 0.55), win.outputs["Y"])
    wave = m2("SINE", m2("ADD", m2("MULTIPLY", diag, 170.0), m2("MULTIPLY", noise.outputs[0], 11.0)), 0)
    # Pointed strokes, and only where the shadow is.
    tooth = m2("MULTIPLY", m2("MAXIMUM", m2("SUBTRACT", wave, 0.1), 0.0), 1.1 * hatch)
    pen = m2("MULTIPLY", tooth, m2("LESS_THAN", lit, 0.66))
    r = steps(nt, stops)
    nt.links.new(m2("SUBTRACT", lit, pen), r.inputs[0])
    nt.links.new(r.outputs[0], em.inputs[0])
    return m


def ink_shell():
    """Seen from outside it is clear, from inside it is ink: an outline."""
    m, nt, em, out = nodes("ink shell")
    em.inputs[0].default_value = srgb(INK)
    geo = nt.nodes.new("ShaderNodeNewGeometry")
    clear = nt.nodes.new("ShaderNodeBsdfTransparent")
    mix = nt.nodes.new("ShaderNodeMixShader")
    nt.links.new(geo.outputs["Backfacing"], mix.inputs[0])
    nt.links.new(em.outputs[0], mix.inputs[1])
    nt.links.new(clear.outputs[0], mix.inputs[2])
    nt.links.new(mix.outputs[0], out.inputs[0])
    return m


GOLD = toon("gold", [(0.0, "#f0932f"), (0.12, "#7d3217"), (0.30, "#cf6f1e"), (0.50, "#f9ad2b"), (0.765, "#a85c1b"), (0.805, "#ffe58c"), (0.955, "#fff9dd")], 0.0, 0.035)
SKIN = toon("skin", [(0.0, "#4c2580"), (0.46, "#7340b4"), (0.86, "#8f5cd6")], 0.09)
INK_M, SHELL = flat("ink", INK), ink_shell()
SHINE = flat("shine", "#fff7d6")
WHITE = flat("white", "#ffffff")
DARK = flat("socket", "#3a1530")


def link(ob, parent=None):
    scene.collection.objects.link(ob)
    ob.parent = parent
    return ob


def empty(name, parent=None, loc=(0, 0, 0)):
    ob = link(bpy.data.objects.new(name, None), parent)
    ob.location = loc
    return ob


def add(name, bm, mat, parent=None, outline=0.0):
    me = bpy.data.meshes.new(name)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.to_mesh(me)
    bm.free()
    ob = link(bpy.data.objects.new(name, me), parent)
    me.materials.append(mat)
    for p in me.polygons:
        p.use_smooth = True
    if outline:
        me.materials.append(SHELL)
        m = ob.modifiers.new("outline", "SOLIDIFY")
        m.thickness = outline * (2.0 if SMALL else 1)
        m.offset = 1
        m.use_flip_normals = True
        m.use_rim = False
        m.material_offset = 1
        # Thin where the light hits, heavy on the far side, like a pen.
        g = ob.vertex_groups.new(name="ink")
        for v in me.vertices:
            d = Vector((v.co.x, v.co.y, 0)).normalized().dot(Vector((0.55, -0.83, 0)))
            g.add([v.index], 0.20 + 0.80 * max(0.0, 0.5 + 0.5 * d) ** 1.2, "REPLACE")
        m.vertex_group = "ink"
    return ob


def tube(name, pts, radii, mat, parent, seg=18, closed=False, squash=1.0, outline=0.0):
    bm = bmesh.new()
    rows, n = [], len(pts)
    for i, (p, r) in enumerate(zip(pts, radii)):
        a, b = (pts[i - 1], pts[(i + 1) % n]) if closed else (pts[max(i - 1, 0)], pts[min(i + 1, n - 1)])
        t = (b - a).normalized()
        ref = Vector((0, 0, 1)) if abs(t.z) < 0.9 else Vector((0, 1, 0))
        side = t.cross(ref).normalized()
        up = side.cross(t)
        rows.append([bm.verts.new(p + side * math.cos(q) * r + up * math.sin(q) * r * squash) for q in (TAU * j / seg for j in range(seg))])
    pairs = list(zip(rows, rows[1:])) + ([(rows[-1], rows[0])] if closed else [])
    for a, b in pairs:
        for j in range(seg):
            bm.faces.new((a[j], a[(j + 1) % seg], b[(j + 1) % seg], b[j]))
    if not closed:
        bm.faces.new(rows[0])
        bm.faces.new(rows[-1])
    return add(name, bm, mat, parent, outline)


root = empty("root")
turn = empty("turn", root)
band = empty("band", turn)  # turns round the eye

# --- Ring: one plain band, domed and polished. No stone, no edges, no marks. -----
def dome(n=22):
    """Section of the band, (radius, depth): a round front, a flatter back."""
    out = []
    for i in range(n):
        a = TAU * i / n
        out.append((0.857 - 0.207 * math.cos(a), (0.250 if math.sin(a) > 0 else 0.200) * math.sin(a)))
    return out


PROFILE = dome()


def wobble(a):
    return 1 + 0.008 * math.sin(2 * a + 0.7) + 0.005 * math.sin(3 * a + 2.1)


def on_ring(a, r, z):
    w = wobble(a)
    # Heavier at the bottom.
    r = 0.65 + (r - 0.65) * (1 + 0.10 * math.cos(a - rad(262)))
    r = 0.72 + (r - 0.65) * 0.78
    return Vector((r * w * math.cos(a), r * w * math.sin(a), z))


bm = bmesh.new()
SEG = 288
rows = [[bm.verts.new(on_ring(TAU * i / SEG, r, z)) for r, z in PROFILE] for i in range(SEG)]
for i in range(SEG):
    p, q = rows[i], rows[(i + 1) % SEG]
    for j in range(len(PROFILE)):
        k = (j + 1) % len(PROFILE)
        bm.faces.new((p[j], q[j], q[k], p[k]))
ring = add("ring", bm, GOLD, band, outline=0.062)


# --- Eye ---------------------------------------------------------------------
R, EYE_Z = 0.61, -0.04
socket = empty("socket", turn, (0, 0, EYE_Z))
socket.scale = (1.115,) * 3
bm = bmesh.new()
bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=32, radius=0.80)
bmesh.ops.scale(bm, vec=(1, 1, 0.6), verts=bm.verts)
add("back", bm, SKIN, turn, outline=0.05).location = (0, 0, -0.16)
pts = [Vector((0.722 * math.cos(a), 0.722 * math.sin(a), 0.115)) for a in (TAU * i / 96 for i in range(96))]
tube("inner line", pts, [0.030 + 0.012 * math.cos(TAU * i / 96 - rad(110)) for i in range(96)], INK_M, turn, closed=True)

eye_mat, nt, em, _ = nodes("eye")
co = nt.nodes.new("ShaderNodeTexCoord")
sep = nt.nodes.new("ShaderNodeSeparateXYZ")
nt.links.new(co.outputs["Object"], sep.inputs[0])


def math_node(op, a, b=None):
    n = nt.nodes.new("ShaderNodeMath")
    n.operation = op
    for i, v in enumerate((a, b)):
        if v is None:
            continue
        if isinstance(v, (int, float)):
            n.inputs[i].default_value = v
        else:
            nt.links.new(v, n.inputs[i])
    return n.outputs[0]


def disc(cx, cy, sy=1.0):
    dx = math_node("SUBTRACT", sep.outputs["X"], cx)
    dy = math_node("DIVIDE", math_node("SUBTRACT", sep.outputs["Y"], cy), sy)
    return math_node("SQRT", math_node("ADD", math_node("MULTIPLY", dx, dx), math_node("MULTIPLY", dy, dy)))


def over(below, color, mask):
    n = nt.nodes.new("ShaderNodeMix")
    n.data_type = "RGBA"
    a, b = [s for s in n.inputs if s.type == "RGBA"]
    nt.links.new(mask, n.inputs[0])
    if isinstance(below, str):
        a.default_value = srgb(below)
    else:
        nt.links.new(below, a)
    b.default_value = srgb(color)
    return next(s for s in n.outputs if s.type == "RGBA")


pupil = nt.nodes.new("ShaderNodeValue")
iris = nt.nodes.new("ShaderNodeValue")
iris.outputs[0].default_value = 0.35
wander = nt.nodes.new("ShaderNodeTexNoise")
wander.noise_dimensions = "4D"
wander.inputs["Scale"].default_value = 5.0
nt.links.new(co.outputs["Object"], wander.inputs["Vector"])
BOIL.append(wander.inputs["W"])
c0 = math_node("ADD", disc(0, 0, 1.06), math_node("MULTIPLY", math_node("SUBTRACT", wander.outputs[0], 0.5), 0.045))
col = over("#fffaf0", INK, math_node("LESS_THAN", c0, iris.outputs[0]))
col = over(col, "#12a08c", math_node("LESS_THAN", c0, math_node("SUBTRACT", iris.outputs[0], 0.038)))
# A light crescent low on the iris: inside the iris, outside a disc raised a little.
inner = math_node("LESS_THAN", c0, math_node("SUBTRACT", iris.outputs[0], 0.066))
low_part = math_node("GREATER_THAN", disc(-0.02, 0.10, 1.0), 0.285)
col = over(col, "#4fe3bd", math_node("MULTIPLY", inner, low_part))
col = over(col, INK, math_node("LESS_THAN", c0, pupil.outputs[0]))
nt.links.new(col, em.inputs[0])

bm = bmesh.new()
bmesh.ops.create_uvsphere(bm, u_segments=96, v_segments=64, radius=R)
ball = add("eye", bm, eye_mat, socket)


def half_shell(r, sign):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=96, v_segments=64, radius=r)
    bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(0, 0, 0), plane_no=(0, sign, 0), clear_inner=True)
    return bm


def arc_line(name, r, w, a0, a1, parent, lift=0.0):
    n = 48
    pts = [Vector((math.cos(a) * r * math.cos(lift), math.sin(lift) * r, math.sin(a) * r * math.cos(lift))) for a in (rad(a0 + (a1 - a0) * i / n) for i in range(n + 1))]
    taper = [w * (0.35 + 0.65 * math.sin(math.pi * i / n) ** 0.5) if lift else w * (0.45 + 0.75 * math.sin(math.pi * i / n) ** 0.8) for i in range(n + 1)]
    return tube(name, pts, taper, INK_M, parent)


def lid(name, sign):
    tilt = empty(name + "_tilt", socket)
    ob = add(name, half_shell(R + 0.018, sign), SKIN, tilt)
    m = ob.modifiers.new("t", "SOLIDIFY")
    m.thickness = 0.05
    m.offset = 1
    arc_line(name + "_edge", R + 0.045, 0.052 if SMALL else 0.034, -4, 184, ob)
    if sign > 0:
        arc_line(name + "_crease", R + 0.072, 0.016, 38, 142, ob, lift=rad(27))
    return tilt, ob


up_tilt, up = lid("lid_up", 1)

low_tilt, low = lid("lid_low", -1)

# A smile in one eye: the cheek pushes up from below, round side up.
grin = empty("grin", socket)
CAP, C_R = rad(60), R + 0.082
bm = bmesh.new()
top = bm.verts.new((0, -C_R, 0))
rows = [[bm.verts.new((C_R * math.sin(q) * math.cos(a), -C_R * math.cos(q), C_R * math.sin(q) * math.sin(a))) for a in (TAU * i / 72 for i in range(72))] for q in (CAP * k / 14 for k in range(1, 15))]
for i in range(72):
    bm.faces.new((top, rows[0][i], rows[0][(i + 1) % 72]))
    for a, b in zip(rows, rows[1:]):
        bm.faces.new((a[i], b[i], b[(i + 1) % 72], a[(i + 1) % 72]))
add("cheek", bm, SKIN, grin)
q = CAP
tube("cheek_edge", [Vector((C_R * math.sin(q) * math.cos(a), -C_R * math.cos(q), C_R * math.sin(q) * math.sin(a))) for a in (TAU * i / 72 for i in range(72))], [0.036] * 72, INK_M, grin, closed=True)

# Stars for a job done. They hang in the air: no parent, so the squash leaves them alone.
stars = []
for x, y, r in [(-1.11, 0.66, 0.20), (1.09, 0.34, 0.22), (0.98, 1.12, 0.15), (-1.12, -0.52, 0.13)]:
    bm = bmesh.new()
    vs = [bm.verts.new((math.cos(a) * q, math.sin(a) * q, 0)) for a, q in ((TAU * i / 8, r if i % 2 == 0 else r * 0.30) for i in range(8))]
    bm.faces.new(vs)
    ob = add("star", bm, SHINE)
    ob.location = (x, y, 0.3)
    bm = bmesh.new()
    vs = [bm.verts.new((math.cos(a) * q, math.sin(a) * q, 0)) for a, q in ((TAU * i / 8, r * 1.42 if i % 2 == 0 else r * 0.62) for i in range(8))]
    bm.faces.new(vs)
    add("star_ink", bm, INK_M, ob).location = (0, 0, -0.02)
    stars.append(ob)

# The upper lid's shadow on the eyeball: a flat lilac band that follows it.
m, snt, sem, sout = nodes("lid shadow")
sem.inputs[0].default_value = srgb("#6a4aa0")
clear, smix = snt.nodes.new("ShaderNodeBsdfTransparent"), snt.nodes.new("ShaderNodeMixShader")
smix.inputs[0].default_value = 0.34
snt.links.new(clear.outputs[0], smix.inputs[1])
snt.links.new(sem.outputs[0], smix.inputs[2])
snt.links.new(smix.outputs[0], sout.inputs[0])
shade = add("lid_shadow", half_shell(R + 0.006, 1), m, up)
shade.rotation_euler = (rad(11), 0, 0)

sparks = empty("sparks", socket)
for x, y, r in [(-0.125, 0.150, 0.082), (0.120, -0.130, 0.036)]:
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=32, v_segments=16, radius=r)
    bmesh.ops.scale(bm, vec=(1, 1.12, 0.12), verts=bm.verts)
    ob = add("spark", bm, WHITE, sparks)
    v = Vector((x, y, math.sqrt(R * R - x * x - y * y)))
    ob.location = v * 1.008
    ob.rotation_euler = v.to_track_quat("Z", "Y").to_euler()


# --- Motion ---------------------------------------------------------------------
def bump(t, c, w):
    d = abs((t - c + 0.5) % 1 - 0.5) / w
    return 0.0 if d >= 1 else (1 + math.cos(math.pi * d)) / 2


def ease(x):
    x = max(0.0, min(1.0, x))
    return x * x * (3 - 2 * x)


def spring(x, bounce=1.0):
    """0 to 1 with a cartoon overshoot; x in units of the move."""
    if x <= 0:
        return 0.0
    return 1 - math.exp(-4.2 * x) * math.cos(6.5 * x) * 1.0 if bounce else ease(x)


def track(t, keys, move=0.06, bounce=1.0):
    """Hold a value, then snap to the next with overshoot. Loops: keys[-1] must equal keys[0]."""
    out = keys[0][1]
    for (s0, v0), (s1, v1) in zip(keys, keys[1:]):
        if t >= s1:
            out = v0 + (v1 - v0) * spring((t - s1) / move, bounce)
    return out


def blink(t, *at, w=0.024):
    return max(bump(t, c, w) for c in at)


def pose(t):
    s, c = math.sin(TAU * t), math.cos(TAU * t)
    p = dict(x=0, y=0.03 * s, sq=0.018 * s, yaw=0, pitch=0, roll=0, gx=0, gy=0, up=43, low=43, ut=0, lt=0, pupil=0.19, iris=0.35, spin=0, grin=0, spark=1, star=0)
    if STATE.startswith("icon"):
        p.update(y=0, sq=0, yaw=4, pitch=-2, roll=-8, up=52 if SMALL else 40, low=50 if SMALL else 44, gx=-3, pupil=0.21, iris=0.39 if SMALL else 0.375)
    elif STATE == "look":
        k = round(t * FRAMES) % FRAMES
        col, row = k % 7, k // 7
        gx, gy = -30 + 10 * col, 18 - 9 * row
        p.update(y=0, sq=0, gx=gx, gy=gy, yaw=0.5 * gx, pitch=-0.4 * gy, up=43 + 0.55 * gy, low=43 - 0.5 * gy)
    elif STATE == "idle":
        look = [(0, 0), (0.20, -24), (0.42, 22), (0.64, 0)]
        p["gx"], p["gy"] = track(t, look), track(t, [(0, 0), (0.20, 5), (0.42, -4), (0.64, 0)])
        p["yaw"] = 0.6 * track(t, [(0, 0), (0.22, -24), (0.44, 22), (0.66, 0)], 0.09)
        b = blink(t, 0.20, 0.42, 0.82, 0.88)
        p["up"], p["low"], p["sq"] = 43 - 50 * b, 43 - 34 * b, p["sq"] - 0.05 * b
        p["roll"] = -0.12 * p["yaw"]
    elif STATE == "thinking":
        # Head on one side, the eye searches the ceiling corner, the lower lid squeezes.
        p.update(gx=17 + 8 * s, gy=23 + 3 * math.sin(2 * TAU * t), up=60, low=10 + 5 * s, ut=5, lt=12, roll=-13 + 5 * s, yaw=8, pitch=-9, pupil=0.15, iris=0.34)
        p["y"] = 0.025 * math.sin(2 * TAU * t)
        p["up"] -= 62 * blink(t, 0.62)
        p["spin"] = 7 * math.sin(TAU * t - 0.8)
    elif STATE == "working":
        # Wide awake and busy: the eye jumps from side to side and the ring rocks with it.
        turns = [(0, 25), (0.02, -25), (0.27, 25), (0.52, -25), (0.77, 25)]
        crank = track(t, turns, 0.075)
        push = max(bump(t, q, 0.045) for q in (0.04, 0.29, 0.54, 0.79))
        p.update(gx=-0.8 * crank, gy=7, up=40 - 5 * push, low=36 - 5 * push, ut=-4, yaw=-0.25 * crank, pitch=5 + 3 * push, roll=0.22 * crank,
                 pupil=0.165, iris=0.35, sq=-0.055 * push, y=-0.03 * push)
        p["spin"] = crank
    elif STATE == "waiting":
        # Tall and wide-eyed, looking at you; a hop to be noticed.
        hop = max(0.0, math.sin(math.pi * ease((t - 0.58) / 0.16))) if 0.58 < t < 0.74 else 0.0
        press = bump(t, 0.565, 0.05) + 0.8 * bump(t, 0.755, 0.05)
        b = blink(t, 0.26, 0.34)
        p.update(up=66 - 74 * b, low=62 - 52 * b, pupil=0.255 + 0.012 * s, iris=0.39, gy=2, roll=9 + 2 * s - 14 * hop, y=0.02 * s + 0.11 * hop - 0.06 * press,
                 sq=0.065 + 0.04 * hop - 0.13 * press - 0.04 * b)
    elif STATE == "done":
        # Crouch, jump while the ring spins round a smiling eye, land, hold the smile.
        air = max(0.0, min(1.0, (t - 0.17) / 0.38))
        jump = math.sin(math.pi * air) if 0 < air < 1 else 0.0
        crouch = bump(t, 0.115, 0.115)
        after = (t - 0.55) / 0.13
        land = math.exp(-2.6 * after) * math.cos(5.2 * after) if after > 0 else 0.0
        land *= 1 - ease((t - 0.85) / 0.15)
        smile = ease((t - 0.13) / 0.06) * (1 - ease((t - 0.90) / 0.06))
        p.update(y=-0.10 * crouch + 0.18 * jump - 0.10 * land, sq=-0.17 * crouch + 0.13 * bump(air, 0.18, 0.18) + 0.10 * bump(air, 0.88, 0.12) - 0.20 * land,
                 spin=-360 * ease(air), roll=5 * math.sin(TAU * 2 * t) * smile, up=54 + 10 * smile, low=40 + 14 * smile, gy=7 * smile, pupil=0.21 + 0.05 * smile, iris=0.365 + 0.035 * smile, spark=1 + 0.45 * smile,
                 grin=spring((t - 0.15) / 0.09) * (1 - ease((t - 0.90) / 0.06)), star=t)
    elif STATE == "error":
        # Knocked flat: it sags sideways, the lid slides off, the eye rolls; one weak twitch.
        shake = math.exp(-9 * t) * math.sin(TAU * 9 * t)
        p.update(up=16 + 3 * s, low=40, ut=-27, lt=-11, gy=-16, gx=16 + 4 * s, roll=17 - 9 * shake, yaw=6, pitch=8, pupil=0.085, iris=0.25,
                 sq=-0.19 + 0.014 * s, y=-0.12 + 0.01 * s, x=0.05 * shake)
        p["up"] -= 20 * blink(t, 0.62, w=0.07)
        p["spin"] = 9 * blink(t, 0.62, w=0.05)
    elif STATE == "writing":
        # Eye down, reads a line in steps and snaps back; small nods, the ring stays put.
        k = [(0, -22), (0.10, -8), (0.20, 7), (0.30, 22), (0.50, -22), (0.60, -8), (0.70, 7), (0.80, 22), (0.97, -22)]
        g = track(t, k, 0.035, 0)
        nod = max(bump(t, q, 0.05) for q in (0.12, 0.22, 0.32, 0.62, 0.72, 0.82))
        p.update(gx=g, gy=-15, up=38 - 5 * nod, low=44, yaw=0.45 * g, pitch=10 + 3 * nod, roll=-0.14 * g, pupil=0.18, sq=-0.045 * nod, y=-0.035 * nod)
    elif STATE == "quota":
        # Nodding off: the lid sinks, the head follows, then it catches itself.
        doze = ease(t / 0.62) * (1 - ease((t - 0.70) / 0.045))
        jolt = bump(t, 0.755, 0.05)
        p.update(up=30 - 42 * doze + 16 * jolt, low=36 - 8 * doze, ut=-6, gy=-6 - 14 * doze, gx=4, roll=-5 - 13 * doze + 5 * jolt, pitch=4 + 9 * doze, pupil=0.17, iris=0.34,
                 sq=-0.07 - 0.07 * doze + 0.12 * jolt, y=-0.05 - 0.05 * doze + 0.07 * jolt)
    elif STATE == "offline":
        # Asleep: closed, slow breath.
        p.update(up=-34, low=46, sq=-0.05 + 0.035 * s, y=-0.04 + 0.012 * s, roll=-6, pitch=6)
    return p


spark_sizes = [(o, 1.0) for o in scene.objects if o.name.startswith("spark") and o.type == "MESH"]
wob = empty("wobble")
tex = bpy.data.textures.new("wobble", "CLOUDS")
tex.noise_scale = 0.55
tex.cloud_type = "COLOR"
for ob in [o for o in scene.objects if o.type == "MESH"]:
    d = ob.modifiers.new("boil", "DISPLACE")
    d.texture = tex
    d.texture_coords = "OBJECT"
    d.texture_coords_object = wob
    d.direction = "RGB_TO_XYZ"
    d.space = "GLOBAL"
    d.strength = 0.045
    d.mid_level = 0.5
    ob.modifiers.move(len(ob.modifiers) - 1, 0)

ANIM = [root, turn, band, grin, *stars, *[o for o, _ in spark_sizes], ball, up, low, up_tilt, low_tilt, sparks]


def apply(t, frame=None):
    p = pose(t)
    q = p["sq"]
    # Volume stays: wider when flat, thinner when tall. The base keeps its place.
    root.scale = (1 - 0.8 * q, 1 + q, 1 - 0.8 * q)
    root.location = (p["x"], p["y"] + q * 0.9, 0)
    turn.rotation_euler = (rad(p["pitch"] + 7), rad(p["yaw"] - 11), rad(p["roll"]))
    band.rotation_euler = (0, 0, rad(p["spin"]))
    grin.rotation_euler = (rad(20 - 33 * p["grin"]), 0, 0)
    grin.scale = (1, 1, 1) if p["grin"] > 0.02 else (0.001,) * 3
    sparks.scale = (1, 1, 1)
    for ob, size0 in spark_sizes:
        ob.scale = (size0 * p["spark"], size0 * p["spark"], 1)
    for k, ob in enumerate(stars):
        life = (p["star"] - 0.27 - 0.05 * k) / 0.42
        g = math.sin(math.pi * ease(life)) ** 0.6 if 0 < life < 1 else 0.0
        ob.scale = (max(g, 0.001),) * 3
        ob.rotation_euler = (0, 0, rad(-30 + 75 * life))
    ball.rotation_euler = (rad(-p["gy"] - 5), rad(p["gx"] + 8), 0)
    sparks.rotation_euler = (rad(-p["gy"] * 0.8), rad(p["gx"] * 0.8), 0)
    up.rotation_euler = (rad(-p["up"]), 0, 0)
    low.rotation_euler = (rad(p["low"]), 0, 0)
    up_tilt.rotation_euler = (0, 0, rad(p["ut"]))
    low_tilt.rotation_euler = (0, 0, rad(p["lt"]))
    pupil.outputs[0].default_value = p["pupil"]
    iris.outputs[0].default_value = p["iris"]
    drawing = 0 if frame is None else (frame // 3) % 3
    for w in BOIL:
        w.default_value = drawing * 0.35
    wob.location = (drawing * 1.7, drawing * 2.3, 0)
    if frame is not None:
        for w in BOIL:
            w.keyframe_insert("default_value", frame=frame)
        wob.keyframe_insert("location", frame=frame)
        for ob in ANIM:
            for path in ("location", "rotation_euler", "scale"):
                ob.keyframe_insert(path, frame=frame)
        for n in (pupil, iris):
            n.outputs[0].keyframe_insert("default_value", frame=frame)


cam = bpy.data.cameras.new("c")
cam.lens, cam.sensor_width = 112, 36
# The two states that jump need the air above, not the floor below.
cam.shift_y = {"waiting": 0.0, "done": -0.01}.get(STATE, -0.045)
eye = link(bpy.data.objects.new("c", cam))
eye.location = (0, 0.62, 9.3)
eye.rotation_euler = (-math.atan2(0.62 - 0.14, 9.3), 0, 0)
scene.camera = eye

scene.render.engine = "CYCLES"
prefs = bpy.context.preferences.addons["cycles"].preferences
try:
    prefs.compute_device_type = "METAL"
    prefs.get_devices()
    for d in prefs.devices:
        d.use = True
    scene.cycles.device = "GPU"
except Exception as e:  # CPU is fine, only slower
    print("gpu off:", e)
scene.cycles.samples = SAMPLES
scene.cycles.use_adaptive_sampling = False
scene.cycles.use_denoising = False
scene.cycles.max_bounces = 0
scene.cycles.transparent_max_bounces = 24
scene.render.use_persistent_data = True
scene.render.film_transparent = True
scene.render.resolution_x = scene.render.resolution_y = SIZE
scene.render.fps = FPS
scene.view_settings.view_transform = "Standard"
scene.view_settings.look = "None"
scene.render.image_settings.file_format = "PNG"
scene.render.image_settings.color_mode = "RGBA"

if WHICH == "all":
    os.makedirs(OUT, exist_ok=True)
    scene.frame_start, scene.frame_end = 0, FRAMES - 1
    for f in range(FRAMES + 1):
        apply(f / FRAMES, f)
    if BLEND:
        bpy.ops.wm.save_as_mainfile(filepath=BLEND)
    scene.render.filepath = os.path.join(OUT, "f####.png")
    bpy.ops.render.render(animation=True)
else:
    apply(float(WHICH))
    scene.render.filepath = OUT
    bpy.ops.render.render(write_still=True)
print("saved", OUT)
