"""theONEBOT crew: the six helpers, in the same ink as the ring.

blender -b --factory-startup --python crew.py -- <folder> <who> [moods|all] [size] [samples]

Who: sage wren rook grak pip nib. Moods: idle blink thinking working waiting done
tired error asleep. Each mood gives two pictures: `<mood>.png` with the cloth left
black, and `<mood>-tint.png` with the cloth alone (red = how much of the pixel is
cloth, green = its tone), so the app can dye it in any colour. build.py packs them.
"""
import math
import os
import sys

argv = sys.argv[sys.argv.index("--") + 1 :]
DIR, WHO = argv[0], argv[1]
MOODS = ["idle", "blink", "thinking", "working", "waiting", "done", "tired", "error", "asleep"]
if len(argv) > 2 and argv[2] != "all":
    MOODS = argv[2].split(",")
PX = int(argv[3]) if len(argv) > 3 else 384
RAYS = int(argv[4]) if len(argv) > 4 else 24
HERE = os.path.dirname(os.path.abspath(__file__))
MAGE = open(os.path.join(HERE, "mage.py")).read()
CUT = '\nroot = empty("root")\n'


def load(code, state):
    """Runs a part of mage.py on an empty scene and hands back its names."""
    names = {"__file__": os.path.join(HERE, "mage.py"), "__name__": "mage"}
    sys.argv = ["blender", "--", DIR, state, str(PX), str(RAYS), "0"]
    exec(compile(code, "mage.py", "exec"), names)
    return names


def shoot(names, cloth, mood):
    """The two pictures of one mood."""
    bpy, scene = names["bpy"], names["scene"]
    ramp = next(n for n in cloth.node_tree.nodes if n.type == "VALTORGB").color_ramp.elements
    for el in ramp:
        el.color = (0, 0, 0, 1)
    scene.render.filepath = os.path.join(DIR, mood + ".png")
    bpy.ops.render.render(write_still=True)
    undo = []
    for m in bpy.data.materials:
        em = next((n for n in m.node_tree.nodes if n.type == "EMISSION"), None) if m.node_tree else None
        if not em or m == cloth:
            continue
        link = em.inputs[0].links[0].from_socket if em.inputs[0].links else None
        undo.append((m, em, link, tuple(em.inputs[0].default_value)))
        if link:
            m.node_tree.links.remove(em.inputs[0].links[0])
        em.inputs[0].default_value = (0, 0, 0, 1)
    for el, tone in zip(ramp, (0.1, 0.4, 0.7, 1.0)):
        el.color = (1, tone, 0, 1)
    scene.view_settings.view_transform = "Raw"
    scene.render.filepath = os.path.join(DIR, mood + "-tint.png")
    bpy.ops.render.render(write_still=True)
    scene.view_settings.view_transform = "Standard"
    for m, em, link, color in undo:
        em.inputs[0].default_value = color
        if link:
            m.node_tree.links.new(link, em.inputs[0])


os.makedirs(DIR, exist_ok=True)

if WHO == "sage":
    # The wizard has a script of his own: take one moment of each loop.
    BODY = MAGE.split('\nif WHICH == "all"')[0]
    MOMENT = {"idle": ("idle", 0.20), "blink": ("idle", 0.40), "thinking": ("thinking", 0.30), "working": ("working", 0.22), "waiting": ("waiting", 0.06), "done": ("done", 0.36), "tired": ("idle", 0.10), "error": ("error", 0.76), "asleep": ("asleep", 0.45)}
    for mood in MOODS:
        state, t = MOMENT[mood]
        g = load(BODY, state)
        if mood in ("tired", "error"):
            own = g["pose"]
            extra = {
                "tired": dict(lid=2, brow=16, browup=-0.02, nod=11, hroll=-8, gx=0, gy=-6, tip=0.95, beard=0.1, haty=-0.06, hatp=6, lean=-3, al=(10, 0, -8)),
                "error": dict(lid=60, brow=15, browup=0.05, hatr=-9, hatp=-6, tip=-0.5),
            }[mood]
            g["pose"] = lambda t, own=own, extra=extra: {**own(t), **extra}
            if mood == "tired":
                drop = g["ball_"]("sweat", 0.12, g["flat"]("sweatfill", "#9bd8ff"), g["head"], (0.66, 0.36, 0.42), (0.8, 1.25, 0.6), 0.036)
                drop.rotation_euler = (0, 0, -0.35)
            else:
                bang = g["sign"]("bang", [[(0.0, 0.34), (0.0, 0.16), (0.0, -0.02)]], 0.075, g["flat"]("bangfill", "#ff5a48"), (0.0, -0.22))
                bang.location, bang.rotation_euler = (1.18, 1.02, 0.2), (0, 0, -0.16)
        g["apply"](t)
        cam = g["cam"]
        cam.lens = 36 * 11.5 / 3.95
        cam.shift_x = cam.shift_y = 0
        g["eye"].location = (0.02, 0.42, 11.5)
        g["eye"].rotation_euler = (0, 0, 0)
        shoot(g, g["CLOTH"], mood)
    print("saved", DIR)
    sys.exit(0)

globals().update(load(MAGE.split(CUT)[0], "idle"))
Euler = __import__("mathutils").Euler

GREEN = toon("orc", [(0.0, "#1f4a33"), (0.36, "#3f8a43"), (0.62, "#79bf52"), (0.95, "#c4ec8a")], 0.10)
MOSS = toon("goblin", [(0.0, "#4a4a86"), (0.36, "#6f93a8"), (0.60, "#a9d3bd"), (0.95, "#e6f8dc")], 0.08)
TAN = toon("tan", [(0.0, "#7a2f2a"), (0.40, "#b5653f"), (0.66, "#dc9560"), (0.95, "#f8c898")], 0.06)
COPPER = toon("copper", [(0.0, "#7d2418"), (0.36, "#cc4f1f"), (0.62, "#f58a2e"), (0.93, "#ffd07a")], 0.12)
AUBURN = toon("auburn", [(0.0, "#47141f"), (0.36, "#8f2f2b"), (0.62, "#cf5a34"), (0.93, "#ffab6b")], 0.12)
BROWN = toon("brown", [(0.0, "#22101c"), (0.38, "#4a2a2c"), (0.66, "#7a4a38"), (0.95, "#b98058")], 0.12)
COAL = toon("coal", [(0.0, "#120e22"), (0.45, "#2a2744"), (0.74, "#4b4a78"), (0.95, "#8a8fc4")], 0.10)
STEEL = toon("steel", [(0.0, "#2a2f4d"), (0.36, "#5c6788"), (0.62, "#9aa8c4"), (0.93, "#eef4ff")], 0.14)
IVORY = toon("ivory", [(0.0, "#a8845c"), (0.36, "#e6cf9e"), (0.58, "#fff4d4"), (0.95, "#ffffff")], 0.06)
LEATHER = toon("leather", [(0.0, "#35151a"), (0.36, "#6b3320"), (0.62, "#a05a30"), (0.93, "#dc9a55")], 0.14)
ROSE = flat("rose", "#ff8f7c")

root = empty("root")
body = empty("body", root)
head = empty("head", body)
EYES, MOUTHS, SIGNS = [], {}, {}
FACE = dict(at=(0, 0.12, 0.04), r=(0.50, 0.46, 0.43))


def skin(x, y, lift=0.02):
    """A point on the front of the face, from its middle."""
    (cx, cy, cz), (rx, ry, rz) = FACE["at"], FACE["r"]
    return V((cx + x, cy + y, cz + rz * math.sqrt(max(0.02, 1 - (x / rx) ** 2 - (y / ry) ** 2)) + lift))


def line_(name, pts, w, parent=None, mat=None, taper=True):
    n = len(pts)
    radii = [w * (0.35 + 0.65 * math.sin(math.pi * (0.06 + 0.88 * i / (n - 1)))) if taper else w for i in range(n)]
    return tube(name, [V(p) for p in pts], radii, mat or INK_M, parent or head, squash=0.7)


def face(mat, at, r, outline=0.05):
    FACE.update(at=at, r=r)
    return ball_("face", 1.0, mat, head, at, r, outline)


def eye_pair(x, y, r, lid_color, brow_mat, iris=None, sink=0.10, brow_w=0.075, brow_y=0.24, tall=1.12):
    for sx in (-1, 1):
        e = empty("eye", head)
        e.location = skin(x * sx, y, -sink)
        e.rotation_euler = (rad(-3), rad(10 * sx), 0)
        white = ball_("white", r, flat("eyewhite", "#fffaf0"), e, (0, 0, 0), (0.92, tall, 0.55), 0.034)
        look = empty("look", e)
        if iris:
            ball_("iris", r * 0.70, flat("iris", iris), look, (0, 0, r * 0.30), (0.92, 1.10, 0.36), 0.012)
        ball_("pupil", r * (0.42 if iris else 0.52), INK_M, look, (0, 0, r * 0.46), (0.9, 1.18, 0.22), 0)
        ball_("glint", r * 0.17, WHITE, look, (-r * 0.17, r * 0.27, r * 0.58), (1, 1, 0.3), 0)
        lid = empty("lid", e)
        bm = bmesh.new()
        bmesh.ops.create_uvsphere(bm, u_segments=28, v_segments=20, radius=r * 1.13)
        bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(0, 0, 0), plane_no=(0, -1, 0), clear_outer=True)
        bmesh.ops.scale(bm, vec=(0.94, tall, 0.80), verts=bm.verts)
        add("lidskin", bm, flat("lid", lid_color), lid, 0.026)
        k = r / 0.165
        tube("lash", [V((0.166 * k * math.cos(a), -0.004, 0.142 * k * math.sin(a))) for a in (rad(4 + 172 * i / 20) for i in range(21))], [0.013 + 0.012 * math.sin(math.pi * i / 20) for i in range(21)], INK_M, lid)
        brow = empty("brow", head)
        brow.location = skin(x * sx, y + brow_y, 0.03)
        q = r / 0.18
        sweep("browhair", [(-0.15 * q * sx, -0.01, 0.0), (0.0, 0.035, 0.03), (0.13 * q * sx, 0.02, 0.0), (0.22 * q * sx, -0.03, -0.04)], [brow_w * 0.6, brow_w, brow_w * 0.8, 0.010], brow_mat, brow, n=16, seg=14, squash=0.8, outline=0.034)
        arc = empty("smile", e, (0, -0.03, r * 0.95))
        tube("smileline", [V((r * 0.92 * math.cos(a), r * 0.86 * math.sin(a), 0)) for a in (rad(8 + 164 * i / 20) for i in range(21))], [0.020 + 0.022 * math.sin(math.pi * i / 20) for i in range(21)], INK_M, arc)
        EYES.append((look, lid, brow, white, arc, sx, brow.location.copy()))


def mouths(y, w, tooth=False):
    """One drawing for each thing a mouth has to say."""
    def arc(k, x0=-1.0, x1=1.0):
        return [skin(w * u, y + k * (u * u - 0.5)) for u in (x0 + (x1 - x0) * i / 16 for i in range(17))]

    for name, pts in {
        "smile": arc(0.10),
        "flat": [skin(w * (0.10 + 0.55 * u), y + 0.015 * u) for u in (-1 + 2 * i / 12 for i in range(13))],
        "frown": arc(-0.085, -0.75, 0.75),
        "wave": [skin(w * 0.85 * u, y + 0.026 * math.sin(u * 7.5)) for u in (-1 + 2 * i / 24 for i in range(25))],
    }.items():
        MOUTHS[name] = empty(name, head)
        line_(name, pts, 0.026, MOUTHS[name])
    for name, sx, sy in (("open", 1.0, 0.92), ("small", 0.55, 0.62)):
        m = MOUTHS[name] = empty(name, head)
        c = skin(0, y - (0.02 if name == "open" else 0), -0.015)
        ball_("hole", w * 0.86, flat("mouthfill", "#7a1420"), m, c, (sx, sy, 0.34), 0.038)
        ball_("tongue", w * 0.50, flat("tonguefill", "#ff7a6e"), m, c + V((0, -w * 0.42 * sy, w * 0.22)), (1.25 * sx, 0.70 * sy, 0.22), 0)
        if tooth and name == "open":
            ball_("tooth", w * 0.30, WHITE, m, c + V((0, w * 0.52, w * 0.24)), (1.5, 0.55, 0.2), 0)


def cheeks(x, y, r, mat=ROSE):
    for sx in (-1, 1):
        ob = ball_("cheek", r, mat, head, skin(x * sx, y, 0.0), (1.1, 0.72, 0.16), 0)
        ob.rotation_euler = (0, rad(38 * sx), 0)


def tunic(mat, radii, bottom=-1.10, belt=None, hem=None, folds=0.035, squash=0.74):
    top = 0.10
    ys = [top + (bottom - top) * u for u in (0, 0.33, 0.68, 1.0)]
    sweep("tunic", [(0, y, 0) for y in ys], radii, mat, body, n=26, seg=72, squash=squash, outline=0.06, folds=folds, nf=8)
    if hem:
        r = radii[-1]
        pts = [V((r * math.cos(a) * (1 + folds * math.sin(8 * a + 0.6)), bottom + 0.03, squash * r * math.sin(a) * (1 + folds * math.sin(8 * a + 0.6)))) for a in (TAU * i / 96 for i in range(96))]
        tube("hem", pts, [0.050] * 96, hem, body, closed=True, outline=0.034)
    if belt:
        y, r = belt
        pts = [V((r * math.cos(a), y + 0.02 * math.sin(2 * a), squash * r * math.sin(a))) for a in (TAU * i / 80 for i in range(80))]
        tube("belt", pts, [0.075] * 80, LEATHER, body, closed=True, squash=0.7, outline=0.036)
        b = empty("buckle", body, (0.0, y + 0.02, squash * r + 0.07))
        tube("bucklering", [V((0.115 * math.cos(a), 0.105 * math.sin(a), 0)) for a in (TAU * i / 32 for i in range(32))], [0.036] * 32, GOLD, b, closed=True, outline=0.030)


def boots(mat, x=0.28, y=-1.22, z=0.30, r=0.215):
    for sx in (-1, 1):
        ball_("boot", r, mat, body, (x * sx, y, z), (1.0, 0.70, 1.35), 0.05)
        ball_("leg", r * 0.75, mat, body, (x * sx, y + 0.13, z - 0.10), (1.0, 1.0, 1.0), 0.04)


ARMS = {}


def arm(sx, mat, flesh, cuff=GOLD, thick=1.0, shoulder=(0.32, -0.12, 0.06)):
    s = V((shoulder[0] * sx, shoulder[1], shoulder[2]))
    a = empty("arm", body, s)
    end = V((0.72 * sx, -0.56, 0.44)) - s
    sweep("sleeve", [(0, 0, 0), tuple(end * 0.5 + V((0.05 * sx, 0.02, 0))), tuple(end * 0.86)], [0.155 * thick, 0.185 * thick, 0.205 * thick], mat, a, n=16, seg=28, squash=0.88, outline=0.052)
    if cuff:
        sweep("cuff", [tuple(end * 0.80), tuple(end * 0.90)], [0.206 * thick, 0.214 * thick], cuff, a, n=4, seg=28, squash=0.88, outline=0.034)
    h = empty("hand", a, end)
    closed, palm = empty("closed", h), empty("palm", h)
    ball_("fist", 0.135 * thick, flesh, closed, (0, 0, 0.02), (1.0, 0.95, 0.9), 0.045)
    for k in range(3):
        ball_("finger", 0.056 * thick, flesh, closed, (-0.05 * sx, (0.075 - 0.075 * k) * thick, 0.105 * thick), (1.45, 0.72, 0.9), 0.03, 20)
    ball_("openpalm", 0.145 * thick, flesh, palm, (0, 0.02, 0.05), (1.0, 1.0, 0.55), 0.045)
    for k, deg in enumerate((52, 84, 114, 150)):
        d = V((math.cos(rad(deg)) * sx, math.sin(rad(deg)), 0))
        n = (0.205, 0.250, 0.235, 0.195)[k] * thick
        sweep("openfinger", [d * 0.08 + V((0, 0.02, 0.05)), d * (0.6 * n + 0.04) + V((0, 0.02, 0.06)), d * (n + 0.05) + V((0, 0.02, 0.06))], [0.058 * thick, 0.062 * thick, 0.050 * thick], flesh, palm, n=8, seg=14, squash=0.85, outline=0.040)
    ARMS[sx] = (a, h, closed, palm, s, end)
    return h


def reach(sx, goal, palm=False, twist=0.0):
    a, h, closed, open_, s, end = ARMS[sx]
    goal = V((goal[0] * sx, goal[1], goal[2]))
    up = max(0.0, goal.y + 0.10)
    a.location = s + V((0.08 * sx * min(1.0, up * 2), 0.16 * up, 0.08 * min(1.0, max(0.0, goal.z - 0.5) * 2)))
    aim = goal - a.location
    a.rotation_euler = end.rotation_difference(aim).to_euler()
    k = min(1.6, max(0.75, aim.length / end.length))
    a.scale = (k, k, k)
    h.scale = (1 / k,) * 3
    h.rotation_euler = (a.rotation_euler.to_matrix().inverted() @ Euler((0, 0, rad(twist))).to_matrix()).to_euler()
    closed.scale = ((0.001 if palm else 1.0),) * 3
    open_.scale = ((1.12 if palm else 0.001),) * 3


def feather(parent, pts, w, mat, quill=IVORY, outline=0.036):
    """A flat vane with notches along a curved shaft."""
    line = curve(pts, 40)
    bm = bmesh.new()
    for side in (-1, 1):
        prev = None
        for i, c in enumerate(line):
            u = i / 40
            t = (line[min(i + 1, 40)] - line[max(i - 1, 0)]).normalized()
            n = V((-t.y, t.x, 0)).normalized()
            wide = w * math.sin(math.pi * min(1.0, 0.10 + 0.90 * u) ** 0.8) ** 0.7
            if side == 1 and 0.42 < u < 0.47 or side == -1 and 0.62 < u < 0.67:
                wide *= 0.45
            if u < 0.16:
                wide = 0.012
            cur = [bm.verts.new(c + V((0, 0, 0.035))), bm.verts.new(c + n * wide * side), bm.verts.new(c - V((0, 0, 0.035)))]
            if prev:
                bm.faces.new((prev[0], cur[0], cur[1], prev[1]))
                bm.faces.new((prev[1], cur[1], cur[2], prev[2]))
            prev = cur
    add("vane", bm, mat, parent, outline)
    tube("shaft", [c + V((0, 0, 0.04)) for c in line], [0.020 * (1 - 0.7 * i / 40) + 0.006 for i in range(41)], quill, parent, outline=0.016)


def wren():
    """Elf scout: long ears, a cap with a red feather, a bow."""
    tunic(CLOTH, [0.27, 0.42, 0.52, 0.68], belt=(-0.56, 0.52), hem=GOLD)
    boots(LEATHER)
    head.location = (0, 0.14, 0.10)
    face(FLESH, (0, 0.12, 0.04), (0.50, 0.465, 0.43))
    for sx in (-1, 1):
        sweep("ear", [(0.40 * sx, 0.08, 0.02), (0.66 * sx, 0.18, 0.0), (0.92 * sx, 0.36, -0.04), (1.10 * sx, 0.60, -0.08)], [0.12, 0.165, 0.105, 0.010], FLESH, head, n=22, seg=20, squash=0.42, outline=0.048)
        line_("earline", [(0.52 * sx, 0.11, 0.13), (0.68 * sx, 0.20, 0.105), (0.86 * sx, 0.34, 0.05)], 0.020)
    eye_pair(0.205, 0.03, 0.175, "#f2a07a", AUBURN, "#2fa86a", brow_w=0.050, brow_y=0.235)
    ball_("nose", 0.062, NOSE, head, skin(0, -0.10, 0.01), (0.9, 0.9, 1.0), 0.028)
    mouths(-0.235, 0.135, tooth=True)
    cheeks(0.33, -0.13, 0.085)
    # Hair: a fringe swept to one side and two locks before the ears.
    for a, b, c, w in (
        ((0.10, 0.50, 0.36), (-0.20, 0.40, 0.50), (-0.44, 0.16, 0.36), 0.15),
        ((0.14, 0.52, 0.36), (0.02, 0.38, 0.54), (-0.14, 0.24, 0.52), 0.12),
        ((0.12, 0.50, 0.34), (0.32, 0.40, 0.46), (0.45, 0.17, 0.34), 0.13),
        ((-0.43, 0.24, 0.20), (-0.54, -0.04, 0.24), (-0.44, -0.34, 0.26), 0.105),
        ((0.43, 0.24, 0.20), (0.54, -0.04, 0.24), (0.46, -0.32, 0.26), 0.105),
    ):
        sweep("hair", [a, b, c], [w * 0.8, w, 0.010], AUBURN, head, n=18, seg=18, squash=0.62, outline=0.048)
    # Cap: a soft crown and a brim that ends in a point.
    cap = empty("cap", head, (0.0, 0.44, 0.0))
    cap.rotation_euler = (rad(-7), 0, rad(-7))
    sweep("crown", [(0.02, -0.04, -0.02), (0.02, 0.18, -0.03), (0.10, 0.38, -0.06), (0.30, 0.50, -0.10)], [0.50, 0.44, 0.29, 0.05], CLOTH, cap, n=26, seg=40, squash=0.90, outline=0.055)
    bm = bmesh.new()
    SEG, RING = 96, [(0.40, 0.05), (0.62, 0.045), (0.70, 0.0), (0.62, -0.045), (0.40, -0.03)]
    rows = []
    for i in range(SEG):
        a = TAU * i / SEG
        tip = max(0.0, math.cos(a + 0.42)) ** 7
        rows.append([bm.verts.new((r * (1 + 0.42 * tip * (r > 0.5)) * math.cos(a), h + 0.06 * math.sin(a) ** 2 - 0.02 + 0.07 * max(0, -math.cos(a)) * r, 0.88 * r * (1 + 0.42 * tip * (r > 0.5)) * math.sin(a))) for r, h in RING])
    for i in range(SEG):
        p, q = rows[i], rows[(i + 1) % SEG]
        for j in range(len(RING)):
            k = (j + 1) % len(RING)
            bm.faces.new((p[j], q[j], q[k], p[k]))
    add("brim", bm, CLOTH, cap, 0.055)
    tube("band", [V((0.49 * math.cos(a), 0.085, 0.45 * math.sin(a))) for a in (TAU * i / 64 for i in range(64))], [0.045] * 64, GOLD, cap, closed=True, squash=0.6, outline=0.030)
    f = empty("plume", cap, (-0.40, 0.10, 0.30))
    feather(f, [(0, 0, 0), (-0.14, 0.26, 0), (-0.20, 0.56, 0), (-0.06, 0.86, 0)], 0.135, toon("plume", [(0.0, "#7d1230"), (0.34, "#d42a3e"), (0.60, "#ff5b52"), (0.93, "#ffc2a0")], 0.10))
    h = arm(-1, CLOTH, FLESH, LEATHER)
    arm(1, CLOTH, FLESH, LEATHER)
    bow = empty("bow", h)
    sweep("bowwood", [(0.10, -0.80, 0), (-0.12, -0.52, 0), (-0.02, -0.02, 0.0), (-0.12, 0.52, 0), (0.10, 0.80, 0)], [0.022, 0.048, 0.062, 0.048, 0.022], WOOD, bow, n=40, seg=14, outline=0.042)
    tube("string", [V((0.10, -0.79, 0)), V((0.11, 0, 0)), V((0.10, 0.79, 0))], [0.012] * 3, IVORY, bow, outline=0.012)
    return bow, dict(span=3.66, at=(0.0, 0.24), prop=-10, lid=10)


def rook():
    """Ranger: a deep hood, a short beard, a lantern, and a bird on the shoulder."""
    tunic(CLOTH, [0.34, 0.60, 0.74, 0.90], bottom=-1.16, folds=0.05)
    boots(LEATHER, y=-1.24, z=0.44)
    head.location = (0, 0.12, 0.10)
    ball_("dark", 0.60, CLOTH_IN, head, (0, 0.14, -0.14), (1.0, 1.0, 0.8), 0)
    face(TAN, (0, 0.08, 0.08), (0.47, 0.45, 0.42))
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=32, radius=0.70)
    bmesh.ops.scale(bm, vec=(1.0, 1.04, 0.95), verts=bm.verts)
    n = V((0, -0.16, 1)).normalized()
    bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=n * 0.26, plane_no=n, clear_outer=True)
    add("hood", bm, CLOTH, head, 0.0).location = (0, 0.15, -0.02)
    rim = []
    for i in range(72):
        a = TAU * i / 72
        peak = max(0.0, math.sin(a)) ** 10
        rim.append(V((0.615 * math.cos(a), 0.17 + 0.635 * math.sin(a) + 0.13 * peak, 0.28 + 0.10 * math.sin(a) + 0.05 * peak)))
    tube("rim", rim, [0.105 + 0.020 * math.sin(TAU * i / 72) for i in range(72)], CLOTH, head, closed=True, outline=0.055)
    sweep("tail", [(0.0, 0.70, 0.0), (0.12, 0.90, -0.10), (0.36, 1.00, -0.22), (0.58, 0.90, -0.30)], [0.30, 0.21, 0.12, 0.012], CLOTH, head, n=22, seg=24, outline=0.055)
    eye_pair(0.195, 0.04, 0.165, "#c27a4c", BROWN, "#3f8fd0", brow_w=0.062, brow_y=0.235)
    ball_("nose", 0.095, TAN, head, skin(0, -0.10, 0.03), (0.85, 1.0, 1.0), 0.036)
    # Beard along the jaw, cut short.
    for a, b, c, w in (
        ((-0.40, -0.02, 0.18), (-0.42, -0.24, 0.26), (-0.27, -0.44, 0.34), 0.105),
        ((0.40, -0.02, 0.18), (0.42, -0.24, 0.26), (0.27, -0.44, 0.34), 0.105),
        ((-0.20, -0.30, 0.34), (-0.12, -0.42, 0.44), (-0.05, -0.60, 0.42), 0.155),
        ((0.20, -0.30, 0.34), (0.13, -0.42, 0.44), (0.10, -0.58, 0.42), 0.155),
    ):
        sweep("beard", [a, b, c], [w * 0.9, w, 0.012], BROWN, head, n=16, seg=18, squash=0.7, outline=0.046)
    for sx in (-1, 1):
        sweep("whisker", [(0.01 * sx, -0.105, 0.545), (0.12 * sx, -0.135, 0.535), (0.25 * sx, -0.20, 0.45)], [0.045, 0.062, 0.008], BROWN, head, n=14, seg=14, squash=0.7, outline=0.034)
    mouths(-0.255, 0.095)
    clasp = empty("clasp", body, (0, -0.42, 0.52))
    tube("claspring", [V((0.115 * math.cos(a), 0.115 * math.sin(a), 0)) for a in (TAU * i / 32 for i in range(32))], [0.038] * 32, GOLD, clasp, closed=True, outline=0.032)
    ball_("claspstone", 0.080, STONE, clasp, (0, 0, 0.0), (1, 1, 0.6), 0)
    # The bird.
    bird = empty("bird", body, (0.80, -0.02, 0.46))
    bird.rotation_euler = (0, rad(-24), rad(6))
    ball_("birdbody", 0.20, COAL, bird, (0, 0, 0), (0.92, 1.12, 0.95), 0.042)
    ball_("birdhead", 0.150, COAL, bird, (-0.02, 0.255, 0.06), (1, 1, 1), 0.040)
    sweep("beak", [(-0.03, 0.245, 0.17), (-0.06, 0.225, 0.29), (-0.08, 0.17, 0.37)], [0.062, 0.045, 0.008], GOLD, bird, n=10, seg=12, outline=0.028)
    ball_("birdeye", 0.040, WHITE, bird, (0.055, 0.295, 0.185), (1, 1, 0.4), 0.016)
    ball_("birdpupil", 0.020, INK_M, bird, (0.052, 0.293, 0.205), (1, 1, 0.4), 0)
    sweep("wing", [(0.12, 0.10, 0.06), (0.20, -0.06, 0.04), (0.20, -0.30, -0.06)], [0.06, 0.115, 0.012], COAL, bird, n=14, seg=14, squash=0.5, outline=0.036)
    h = arm(-1, CLOTH, TAN, LEATHER, 1.05, (0.40, -0.14, 0.10))
    arm(1, CLOTH, TAN, LEATHER, 1.05, (0.40, -0.14, 0.10))
    lamp = empty("lamp", h)
    tube("lampring", [V((0.075 * math.cos(a), -0.12 + 0.105 * math.sin(a), 0.04)) for a in (TAU * i / 24 for i in range(24))], [0.020] * 24, STEEL, lamp, closed=True, outline=0.022)
    glass = empty("glass", lamp, (0, -0.43, 0.04))
    sweep("lampcap", [(0, 0.12, 0), (0, 0.19, 0), (0, 0.25, 0)], [0.185, 0.130, 0.030], GOLD, glass, n=10, seg=6, outline=0.036)
    sweep("lampbase", [(0, -0.20, 0), (0, -0.135, 0)], [0.180, 0.165], GOLD, glass, n=4, seg=6, outline=0.036)
    sweep("lampglass", [(0, -0.15, 0), (0, 0.0, 0), (0, 0.13, 0)], [0.135, 0.150, 0.135], flat("glow", "#ffd34f"), glass, n=10, seg=18, outline=0.026)
    ball_("flame", 0.080, flat("flame", "#fff8d8"), glass, (0, -0.03, 0.10), (0.75, 1.15, 0.6), 0)
    return lamp, dict(span=3.42, at=(0.0, 0.10), prop=0, lid=16)


def grak():
    """Orc smith: big jaw, two tusks, a topknot and a hammer."""
    tunic(CLOTH, [0.44, 0.68, 0.70, 0.74], belt=(-0.72, 0.725), folds=0.02, squash=0.78)
    boots(LEATHER, x=0.36, r=0.235)
    head.location = (0, 0.10, 0.14)
    face(GREEN, (0, 0.10, 0.02), (0.57, 0.46, 0.45), 0.055)
    jaw = ball_("jaw", 1.0, GREEN, head, (0, -0.14, 0.10), (0.60, 0.31, 0.44), 0.055)
    jaw.rotation_euler = (rad(6), 0, 0)
    for sx in (-1, 1):
        sweep("ear", [(0.48 * sx, 0.10, 0.0), (0.70 * sx, 0.14, 0.0), (0.93 * sx, 0.28, -0.05)], [0.11, 0.150, 0.010], GREEN, head, n=16, seg=18, squash=0.45, outline=0.048)
        tube("earring", [V(((0.66 + 0.062 * math.cos(a)) * sx, -0.045 + 0.070 * math.sin(a), 0.07)) for a in (TAU * i / 20 for i in range(20))], [0.020] * 20, GOLD, head, closed=True, outline=0.020)
    eye_pair(0.215, 0.10, 0.140, "#5fa548", COAL, "#ffb52e", sink=0.05, brow_w=0.095, brow_y=0.165)
    ball_("nose", 0.120, GREEN, head, skin(0, -0.055, 0.03), (1.25, 0.80, 0.9), 0.040)
    for sx in (-1, 1):
        ball_("nostril", 0.026, INK_M, head, skin(0.062 * sx, -0.085, 0.135), (1.0, 0.7, 0.4), 0)
    FACE.update(at=(0, -0.14, 0.10), r=(0.60, 0.31, 0.44))
    mouths(-0.035, 0.250)
    for sx in (-1, 1):
        sweep("tusk", [tuple(skin(0.215 * sx, -0.075, -0.02)), tuple(skin(0.235 * sx, 0.03, 0.05)), tuple(skin(0.250 * sx, 0.155, 0.055))], [0.064, 0.056, 0.008], IVORY, head, n=14, seg=16, outline=0.036)
    # Topknot.
    sweep("scalp", [(0, 0.40, -0.02), (0, 0.55, -0.03), (0, 0.64, -0.04)], [0.26, 0.17, 0.10], COAL, head, n=12, seg=24, outline=0.046)
    tube("knotring", [V((0.105 * math.cos(a), 0.655, -0.04 + 0.105 * math.sin(a))) for a in (TAU * i / 28 for i in range(28))], [0.042] * 28, GOLD, head, closed=True, outline=0.030)
    for pts, w in (([(0, 0.66, -0.04), (0.10, 0.92, -0.04), (0.38, 0.98, -0.02), (0.56, 0.78, 0.0)], 0.150), ([(0, 0.66, -0.04), (0.02, 0.90, -0.02), (0.20, 1.06, 0.0), (0.42, 1.06, 0.02)], 0.110)):
        sweep("knot", pts, [w * 0.6, w, w * 0.9, 0.010], COAL, head, n=22, seg=18, outline=0.046)
    # Fur collar and one shoulder plate.
    for i in range(15):
        a = rad(196 + 148 * i / 14) * -1
        ball_("fur", 0.150, BROWN, body, (0.60 * math.cos(a), -0.10 - 0.13 * math.sin(a) + 0.02 * (i % 2), 0.12 + 0.44 * math.sin(a)), (1.0, 0.85, 0.9), 0.044, 20)
    plate = ball_("plate", 0.29, STEEL, body, (0.66, -0.13, 0.16), (1.0, 0.74, 1.0), 0.050)
    plate.rotation_euler = (0, 0, rad(-26))
    ball_("stud", 0.070, GOLD, body, (0.74, 0.02, 0.38), (1, 1, 0.8), 0.026)
    h = arm(-1, GREEN, GREEN, LEATHER, 1.18, (0.52, -0.18, 0.06))
    arm(1, GREEN, GREEN, LEATHER, 1.18, (0.52, -0.18, 0.06))
    ham = empty("hammer", h)
    sweep("handle", [(0, -0.42, 0), (0.01, 0.10, 0), (0, 0.72, 0)], [0.058, 0.052, 0.060], WOOD, ham, n=24, seg=14, outline=0.044)
    top = empty("hammerhead", ham, (0, 0.76, 0))
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    bmesh.ops.scale(bm, vec=(0.62, 0.34, 0.36), verts=bm.verts)
    bmesh.ops.bevel(bm, geom=bm.edges[:], offset=0.055, segments=2, affect="EDGES")
    add("block", bm, STEEL, top, 0.055)
    for sx in (-1, 1):
        sweep("collar", [(0.17 * sx, 0, 0), (0.23 * sx, 0, 0)], [0.255, 0.255], GOLD, top, n=3, seg=4, squash=1.0, outline=0.030).rotation_euler = (rad(45), 0, 0)
    return ham, dict(span=3.42, at=(0.0, 0.05), prop=8)


def pip():
    """Halfling clerk: ginger curls, freckles, a scarf and a scroll."""
    tunic(LEATHER, [0.28, 0.46, 0.56, 0.62], bottom=-1.02, belt=(-0.62, 0.56), folds=0.02)
    boots(FLESH, x=0.27, y=-1.20, z=0.34, r=0.215)
    for sx in (-1, 1):
        for k in range(3):
            ball_("toecurl", 0.050, COPPER, body, ((0.27 + 0.075 * (k - 1)) * sx, -1.085, 0.50), (1, 0.8, 1), 0.024, 16)
    head.location = (0, 0.12, 0.10)
    face(FLESH, (0, 0.12, 0.04), (0.53, 0.475, 0.44))
    for sx in (-1, 1):
        sweep("ear", [(0.46 * sx, 0.06, 0.0), (0.62 * sx, 0.10, 0.0), (0.76 * sx, 0.24, -0.03)], [0.10, 0.135, 0.012], FLESH, head, n=14, seg=18, squash=0.45, outline=0.046)
    eye_pair(0.210, 0.03, 0.180, "#f2a07a", COPPER, "#7a4a22", brow_w=0.058, brow_y=0.245)
    ball_("nose", 0.085, NOSE, head, skin(0, -0.095, 0.02), (1.1, 0.92, 1.0), 0.034)
    mouths(-0.225, 0.165, tooth=True)
    cheeks(0.34, -0.12, 0.100)
    for x, y in ((-0.30, -0.055), (-0.375, -0.075), (-0.335, -0.02), (0.30, -0.055), (0.375, -0.075), (0.335, -0.02)):
        ball_("freckle", 0.015, flat("freckle", "#b8502f"), head, skin(x, y, 0.004), (1, 1, 0.4), 0, 10)
    CURLS = [(-0.50, 0.26, 0.10, 0.17), (0.50, 0.26, 0.10, 0.17), (-0.46, 0.46, 0.14, 0.19), (0.47, 0.46, 0.14, 0.19), (-0.27, 0.58, 0.26, 0.20), (0.29, 0.59, 0.26, 0.20), (0.01, 0.65, 0.22, 0.21), (-0.33, 0.68, 0.02, 0.20), (0.33, 0.69, 0.02, 0.20), (0.02, 0.80, 0.0, 0.21), (-0.16, 0.46, 0.40, 0.145), (0.12, 0.48, 0.41, 0.150), (0.33, 0.42, 0.34, 0.135), (-0.36, 0.38, 0.32, 0.130)]
    ball_("mop", 0.56, COPPER, head, (0, 0.36, -0.12), (1.0, 0.86, 0.85), 0.05)
    for i, (x, y, z, r) in enumerate(CURLS):
        ball_("curl", r, COPPER, head, (x, y, z), (1.0, 0.94, 0.9), 0.046, 24)
        a0 = 0.8 * i
        line_("curlline", [(x + r * 0.55 * (1 - j / 18) * math.cos(a0 + j * 0.34), y + r * 0.50 * (1 - j / 18) * math.sin(a0 + j * 0.34), z + r * 0.90) for j in range(15)], 0.014)
    # Scarf, dyed like everyone's cloth.
    tube("scarf", [V((0.36 * math.cos(a), -0.26 + 0.035 * math.sin(a + 0.6), 0.10 + 0.34 * math.sin(a))) for a in (TAU * i / 60 for i in range(60))], [0.150] * 60, CLOTH, body, closed=True, squash=0.8, outline=0.050)
    sweep("scarfend", [(0.12, -0.32, 0.42), (0.20, -0.56, 0.52), (0.15, -0.84, 0.56)], [0.105, 0.125, 0.140], CLOTH, body, n=16, seg=20, squash=0.42, outline=0.050)
    for k in (0.03, 0.10):
        line_("scarfline", [(0.02 + 0.27 * i / 8, -0.755 + k + 0.01 * math.sin(i), 0.63) for i in range(9)], 0.016, body, IVORY, False)
    h = arm(-1, IVORY, FLESH, None)
    arm(1, IVORY, FLESH, None)
    scroll = empty("scroll", h)
    bm = bmesh.new()
    grid = [[bm.verts.new((-0.20 + 0.40 * i / 8, -0.24 + 0.62 * j / 10, 0.05 + 0.03 * math.sin(math.pi * i / 8) - d)) for i in range(9)] for d in (0, 0.03) for j in range(11)]
    for g0 in (0, 11):
        for j in range(10):
            for i in range(8):
                a, b = grid[g0 + j], grid[g0 + j + 1]
                bm.faces.new((a[i], a[i + 1], b[i + 1], b[i]) if g0 == 0 else (b[i], b[i + 1], a[i + 1], a[i]))
    add("sheet", bm, flat("paper", "#fff1cf"), scroll, 0.036)
    for y in (-0.26, 0.40):
        sweep("roll", [(-0.25, y, 0.05), (0.25, y, 0.05)], [0.070, 0.070], IVORY, scroll, n=6, seg=18, outline=0.040)
    for k, y in enumerate((0.27, 0.16, 0.05)):
        line_("tick", [(-0.135, y, 0.095), (-0.110, y - 0.026, 0.10), (-0.065, y + 0.030, 0.10)], 0.014, scroll, flat("tickink", "#2fa86a"), False)
        line_("row", [(-0.02 + 0.15 * i / 5, y, 0.10) for i in range(6)], 0.013, scroll, None, False)
    return scroll, dict(span=3.42, at=(0.0, 0.05), prop=-8, lid=12)


def nib():
    """Goblin scribe: ears like sails, a gold monocle and a quill as tall as he is."""
    tunic(CLOTH, [0.24, 0.38, 0.48, 0.62], bottom=-1.06, belt=(-0.60, 0.475), hem=GOLD)
    boots(MOSS, x=0.25, y=-1.20, z=0.32, r=0.185)
    head.location = (0, 0.10, 0.12)
    face(MOSS, (0, 0.10, 0.04), (0.60, 0.43, 0.43))
    inner = flat("inner", "#d98a9c")
    for sx in (-1, 1):
        sweep("ear", [(0.48 * sx, 0.12, 0.0), (0.76 * sx, 0.24, 0.0), (1.06 * sx, 0.38, -0.05), (1.36 * sx, 0.40, -0.10)], [0.13, 0.250, 0.200, 0.010], MOSS, head, n=24, seg=22, squash=0.36, outline=0.050)
        sweep("earinner", [(0.62 * sx, 0.17, 0.085), (0.82 * sx, 0.255, 0.080), (1.14 * sx, 0.365, 0.015)], [0.05, 0.135, 0.010], inner, head, n=18, seg=16, squash=0.18, outline=0)
    eye_pair(0.235, 0.05, 0.215, "#86b3a4", COAL, "#f2b93c", brow_w=0.042, brow_y=0.265)
    ball_("nose", 0.070, MOSS, head, skin(0, -0.125, 0.02), (1.1, 0.85, 1.0), 0.034)
    mouths(-0.240, 0.170)
    for sx in (-1, 1):
        sweep("fang", [tuple(skin(0.125 * sx, -0.215, 0.0)), tuple(skin(0.120 * sx, -0.305, 0.015))], [0.030, 0.004], IVORY, head, n=6, seg=10, outline=0.022)
    mono = empty("monocle", head)
    mono.location = skin(0.235, 0.05, 0.06)
    mono.rotation_euler = (0, rad(10), 0)
    tube("monoring", [V((0.262 * math.cos(a), 0.285 * math.sin(a), 0)) for a in (TAU * i / 40 for i in range(40))], [0.030] * 40, GOLD, mono, closed=True, outline=0.026)
    line_("chain", [(0.235 + 0.20 + 0.10 * math.sin(math.pi * i / 12), -0.09 - 0.36 * i / 12, 0.42 - 0.06 * i / 12) for i in range(13)], 0.014, None, GOLD, False)
    for a, b, c in (((-0.04, 0.50, 0.05), (-0.12, 0.66, 0.05), (-0.26, 0.72, 0.05)), ((0.0, 0.52, 0.05), (0.02, 0.72, 0.05), (-0.04, 0.88, 0.05)), ((0.05, 0.50, 0.05), (0.16, 0.65, 0.05), (0.30, 0.68, 0.05))):
        sweep("tuft", [a, b, c], [0.050, 0.042, 0.006], COAL, head, n=12, seg=12, outline=0.034)
    collar = [V((0.30 * math.cos(a), -0.20 + 0.03 * math.sin(a * 6), 0.06 + 0.28 * math.sin(a))) for a in (TAU * i / 72 for i in range(72))]
    tube("collar", collar, [0.110 + 0.022 * math.sin(TAU * i / 6) for i in range(72)], IVORY, body, closed=True, squash=0.55, outline=0.042)
    h = arm(-1, CLOTH, MOSS, GOLD, 0.92)
    arm(1, CLOTH, MOSS, GOLD, 0.92)
    quill = empty("quill", h)
    feather(quill, [(0.03, -0.34, 0), (0.0, 0.10, 0), (-0.06, 0.58, 0), (0.08, 1.10, 0)], 0.165, toon("vane", [(0.0, "#8f86c8"), (0.34, "#cfc9f0"), (0.56, "#fbf6ff"), (0.95, "#ffffff")], 0.10))
    sweep("point", [(0.030, -0.33, 0), (0.036, -0.42, 0), (0.042, -0.54, 0)], [0.034, 0.040, 0.004], GOLD, quill, n=8, seg=12, outline=0.026)
    return quill, dict(span=3.42, at=(0.0, 0.06), prop=-6)


def drawn(name, strokes, w, color, dot=None):
    ob = empty(name, root)
    for pts in strokes:
        tube(name + " stroke", [V((x, y, 0)) for x, y in pts], [w] * len(pts), color, ob, outline=0.045)
    if dot:
        ball_(name + " dot", w * 1.25, color, ob, (*dot, 0), outline=0.045)
    return ob


def star4(size, mat, line=0.026):
    pts = [(size * (1 if k % 2 == 0 else 0.30) * math.cos(TAU * k / 8), size * (1 if k % 2 == 0 else 0.30) * math.sin(TAU * k / 8)) for k in range(8)]
    ob = empty("star", root)
    bm = bmesh.new()
    bm.faces.new([bm.verts.new((x, y, 0.004)) for x, y in pts])
    add("starfill", bm, mat, ob)
    tube("starline", [V((x, y, 0)) for x, y in pts], [line] * 8, INK_M, ob, closed=True, squash=0.6)
    return ob


def put(mood, ob, at, turn=0.0, k=1.0):
    ob.location, ob.rotation_euler, ob.scale = at, (0, 0, turn), (k, k, k)
    SIGNS.setdefault(mood, []).append((ob, k))


def signs():
    hook = [(0.17 * math.cos(rad(a)), 0.20 + 0.17 * math.sin(rad(a))) for a in range(170, -50, -11)]
    put("waiting", drawn("ask", [hook + [(0.045, 0.02), (0.0, -0.05), (0.0, -0.13)]], 0.062, flat("askfill", "#ffc93c"), (0.0, -0.33)), (0.98, 1.10, 0.5), -0.16, 1.1)
    put("error", drawn("bang", [[(0.0, 0.34), (0.0, 0.16), (0.0, -0.02)]], 0.075, flat("bangfill", "#ff5a48"), (0.0, -0.22)), (0.98, 1.02, 0.5), -0.16, 1.1)
    zed = [(-0.15, 0.15), (-0.05, 0.15), (0.05, 0.15), (0.15, 0.15), (0.05, 0.05), (-0.05, -0.05), (-0.15, -0.15), (-0.05, -0.15), (0.05, -0.15), (0.15, -0.15)]
    blue = flat("zedfill", "#bfe2ff")
    for x, y, k in ((0.86, 0.80, 0.75), (1.08, 1.16, 1.05), (1.34, 1.52, 0.7)):
        put("asleep", drawn("zed", [zed], 0.050, blue), (x, y, 0.5), -0.14, k)
    cream = flat("dotfill", "#fff1cf")
    for x, y, k in ((0.70, 0.86, 0.62), (0.90, 1.06, 0.85), (1.17, 1.26, 1.15)):
        ob = empty("dot", root)
        ball_("dotball", 0.105, cream, ob, (0, 0, 0), (1, 1, 0.6), 0.040, 24)
        put("thinking", ob, (x, y, 0.5), 0, k)
    gold, sky = flat("burstfill", "#ffd94a"), flat("sparkfill", "#6fe3ff")
    for x, y, k in ((-1.36, 0.92, 0.9), (-0.98, 1.34, 1.1), (1.02, 1.36, 1.1), (1.40, 0.92, 0.9)):
        put("done", star4(0.19, gold), (x, y, -0.3), 0.3 * x, k)
    for x, y, k in ((-1.36, 1.02, 1.0), (-0.98, 1.36, 0.7), (-1.44, 0.58, 0.65)):
        put("working", star4(0.19, sky), (x, y, 0.5), 0.2, k)


PROP, VIEW = {"wren": wren, "rook": rook, "grak": grak, "pip": pip, "nib": nib}[WHO]()
signs()
SWEAT = empty("sweat", head)
SWEAT.location = skin(0, 0) * 0 + V((0.60, 0.42, 0.44))
ball_("sweatdrop", 0.105, flat("sweatfill", "#9bd8ff"), SWEAT, (0, 0, 0), (0.85, 1.3, 0.6), 0.036)
BUBBLE = empty("bubble", head)
BUBBLE.location = (0.14, -0.02, 0.62)
ball_("bubbleball", 0.15, flat("bubblefill", "#bfe2ff"), BUBBLE, (0, 0, 0), outline=0.036)
ball_("bubbleshine", 0.042, WHITE, BUBBLE, (-0.05, 0.06, 0.12), (1.2, 0.8, 0.3), 0)

for ob in [o for o in scene.objects if o.type == "MESH"]:
    if "wobble" not in bpy.data.textures:
        tex = bpy.data.textures.new("wobble", "CLOUDS")
        tex.noise_scale, tex.cloud_type = 0.5, "COLOR"
    d = ob.modifiers.new("boil", "DISPLACE")
    d.texture, d.texture_coords = bpy.data.textures["wobble"], "GLOBAL"
    d.direction, d.space, d.strength, d.mid_level = "RGB_TO_XYZ", "GLOBAL", 0.035, 0.5
    ob.modifiers.move(len(ob.modifiers) - 1, 0)

REST = dict(turn=-6, lean=0, nod=1, hyaw=-4, hroll=-3, gx=6, gy=1, lid=48, brow=0, browup=0.0, brow1=0.0, mouth="smile", hand=(0.72, -0.56, 0.44), palm=False, twist=0, grip=(0.74, -0.52, 0.46), prop=0, happy=False, y=0.0, sq=0.0)
POSE = {
    "idle": {},
    "blink": dict(lid=-46),
    "thinking": dict(turn=3, lean=-3, hroll=11, nod=-6, hyaw=8, gx=26, gy=22, lid=54, brow1=0.07, mouth="flat", hand=(0.20, -0.30, 0.86)),
    "working": dict(turn=-12, lean=3, hroll=5, nod=4, hyaw=-12, gx=-24, gy=6, lid=30, brow=-13, browup=-0.03, mouth="flat", grip=(0.92, -0.02, 0.56), prop=14, hand=(0.70, -0.34, 0.66)),
    "waiting": dict(turn=0, lean=-3, hroll=-8, hyaw=0, gx=2, gy=2, lid=64, brow=10, browup=0.05, mouth="small", hand=(1.02, 0.10, 0.50), palm=True, twist=-12),
    "done": dict(turn=0, lean=2, nod=-7, hroll=3, happy=True, browup=0.06, mouth="open", hand=(0.98, 0.44, 0.44), palm=True, twist=-14, grip=(0.92, 0.26, 0.48), prop=16, y=0.10, sq=0.05),
    "tired": dict(turn=-3, lean=-3, nod=12, hroll=-9, hyaw=-4, gx=0, gy=-8, lid=2, brow=15, browup=-0.03, mouth="frown", hand=(0.62, -0.68, 0.42), grip=(0.66, -0.60, 0.44), prop=-6, sq=-0.04),
    "error": dict(turn=0, lean=-2, hroll=8, nod=2, gx=0, gy=0, lid=66, brow=16, browup=0.05, mouth="wave", hand=(0.70, 0.30, 0.56)),
    "asleep": dict(turn=-6, lean=-4, nod=15, hroll=-11, lid=-46, brow=6, browup=-0.05, mouth="flat", hand=(0.58, -0.66, 0.44), sq=-0.03),
}


def strike(mood):
    p = {**REST, **POSE[mood]}
    q = p["sq"]
    root.scale = (1 - 0.6 * q, 1 + q, 1 - 0.6 * q)
    root.location = (0, p["y"] + 1.2 * q, 0)
    body.rotation_euler = (0, rad(p["turn"]), rad(p["lean"]))
    head.rotation_euler = (rad(p["nod"]), rad(p["hyaw"]), rad(p["hroll"]))
    for look, lid, brow, white, arc, sx, b0 in EYES:
        look.rotation_euler = (rad(-p["gy"]), rad(p["gx"]), 0)
        open_ = p["lid"] + (VIEW.get("lid", 0) if p["lid"] > 20 else 0)
        lid.rotation_euler = (rad(-min(72, open_)), 0, rad(5 * sx))
        brow.rotation_euler = (0, 0, rad(-p["brow"] * sx))
        brow.location = b0 + V((0, p["browup"] + (p["brow1"] if sx > 0 else 0), 0))
        arc.scale = ((1.0 if p["happy"] else 0.001),) * 3
        for ob in (look, lid, white):
            ob.scale = ((0.001 if p["happy"] else 1.0),) * 3
    for name, ob in MOUTHS.items():
        ob.scale = ((1.0 if name == p["mouth"] else 0.001),) * 3
    reach(1, p["hand"], p["palm"], p["twist"])
    reach(-1, p["grip"])
    PROP.rotation_euler = (0, 0, rad(VIEW["prop"] - p["prop"]))
    SWEAT.scale = ((1.0 if mood == "tired" else 0.001),) * 3
    BUBBLE.scale = ((1.0 if mood == "asleep" else 0.001),) * 3
    for m, obs in SIGNS.items():
        for ob, k in obs:
            ob.scale = ((k if m == mood else 0.001),) * 3


# Camera and render settings are the wizard's.
exec(compile(MAGE.split("\ncam = ")[1].join(("cam = ", "")).split('\nif WHICH == "all"')[0], "mage.py", "exec"))
cam.lens = 36 * 11.5 / VIEW["span"]
cam.shift_x = cam.shift_y = 0
eye.location = (*VIEW["at"], 11.5)
eye.rotation_euler = (0, 0, 0)
for mood in MOODS:
    strike(mood)
    shoot(globals(), CLOTH, mood)
print("saved", DIR)
