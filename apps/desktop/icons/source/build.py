"""Builds every theONEBOT picture from the Blender models beside this file.

    python3 apps/desktop/icons/source/build.py            icons and splash
    python3 apps/desktop/icons/source/build.py sheets     dashboard animations
    python3 apps/desktop/icons/source/build.py crew       the six bot characters
    python3 apps/desktop/icons/source/build.py media      README picture, from the sheets

Needs Blender on PATH (or $BLENDER), Pillow and NumPy. Icons need macOS
(`iconutil` packs the .icns).
"""

import base64
import io
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = Path(__file__).resolve().parent
DESKTOP = HERE.parents[1]
ROOT = DESKTOP.parents[1]
PUBLIC = ROOT / "dashboard" / "public"
MEDIA = ROOT / "docs" / "media"
INK_DIR = ROOT / "dashboard" / "src" / "mascot" / "ink"

# 16 px, placed by hand: at this size every pixel is a decision.
ART16 = """
................
...pppptTpppp...
..ppppgTTgpppp..
.ppppHGttGspppp.
.ppHHGkkkkGGspp.
.pHHkkwwwwkkGsp.
.pHkwwaaaawwksp.
.pHkwaWkkaawksp.
.pGkwakkkaawksp.
.pGkwakkkaawksp.
.pGkwwaaaawwksp.
.pGGkkwwwwkkGsp.
.ppGGGkkkkGsspp.
..pppsGGGGsppp..
...pppppppppp...
................
"""
KEY = {
    ".": (0, 0, 0, 0),
    "p": (52, 31, 96, 255),
    "k": (43, 18, 38, 255),
    "g": (207, 111, 30, 255),
    "G": (249, 173, 43, 255),
    "H": (255, 229, 140, 255),
    "s": (207, 111, 30, 255),
    "w": (255, 250, 240, 255),
    "W": (255, 255, 255, 255),
    "a": (30, 190, 162, 255),
    "t": (23, 168, 147, 255),
    "T": (120, 244, 216, 255),
}


def icon16() -> Image.Image:
    im = Image.new("RGBA", (16, 16))
    im.putdata([KEY[c] for row in ART16.split() for c in row])
    return im


def squircle(n: int, size: float, ss: int = 4) -> np.ndarray:
    """Coverage of the macOS icon shape, `size` wide, centred in n x n."""
    a = np.abs((np.arange(n * ss) + 0.5) / ss - n / 2) / (size / 2)
    inside = a[None] ** 5 + a[:, None] ** 5 <= 1
    return inside.reshape(n, ss, n, ss).mean((1, 3))


def plate(n: int, ss: int = 3) -> Image.Image:
    """Violet with brush-cut rays: uneven widths, edges that waver along their length."""
    m = n * ss
    y, x = (np.mgrid[0:m, 0:m] + 0.5) / m - 0.5
    y = y - 0.03
    ang, r = np.arctan2(y, x) + 0.09, np.hypot(x, y)
    waver = 0.012 * np.sin(r * 38 + ang * 4) + 0.05 * np.sin(ang * 3) + 0.035 * np.sin(ang * 7 + 1)
    c = np.empty((m, m, 3))
    c[:] = (44, 25, 86)
    c[np.sin((ang + waver) * 11) > 0.1] = (62, 37, 118)
    c = c.reshape(n, ss, n, ss, 3).mean((1, 3))
    return Image.fromarray(np.uint8(c)).convert("RGBA")


def with_mascot(art: Image.Image, n: int, height: float) -> Image.Image:
    """The mascot cut to its own outline, `height` tall, centred on the plate."""
    art = art.crop(art.getchannel("A").getbbox())
    r = art.resize((round(height * art.width / art.height), round(height)), Image.LANCZOS)
    at = ((n - r.width) // 2, round((n - r.height) / 2))
    base, shadow, layer = plate(n), Image.new("RGBA", (n, n)), Image.new("RGBA", (n, n))
    d = round(n * 0.022)
    shadow.paste((22, 9, 46, 200), (at[0] + d, at[1] + d), r.getchannel("A"))
    layer.paste(r, at)
    base.alpha_composite(shadow)
    base.alpha_composite(layer)
    return base


def tile(art: Image.Image, size: float, k: float, n: int = 1024) -> Image.Image:
    """The app icon: rounded plate `size` wide, the mascot k of it tall."""
    m = squircle(n, size)
    edge = np.clip(m - np.roll(m, round(n * 0.006), 0), 0, 1)
    a = np.asarray(with_mascot(art, n, size * k), float).copy()
    a[..., :3] += edge[..., None] * np.array([70, 60, 80.0])
    a[..., 3] = m * 255
    out, drop = Image.new("RGBA", (n, n)), Image.new("RGBA", (n, n))
    drop.paste((0, 0, 0, 110), (0, round(n * 0.010)), Image.fromarray(np.uint8(m * 255)))
    out.alpha_composite(drop.filter(ImageFilter.GaussianBlur(n * 0.010)))
    out.alpha_composite(Image.fromarray(np.uint8(np.clip(a, 0, 255))))
    return out


def blender(*args: str, script: str = "mascot.py") -> None:
    cmd = [os.environ.get("BLENDER", "blender"), "-b", "--factory-startup", "--python-exit-code", "3", "--python"]
    subprocess.run([*cmd, HERE / script, "--", *args], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def icons() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        for name in ("icon", "icon-small"):
            blender(f"{tmp}/{name}.png", name, "1024", "48", "0")
        full, simple = (Image.open(f"{tmp}/{n}.png").convert("RGBA") for n in ("icon", "icon-small"))

        # macOS leaves a margin round the plate; other systems and the web do not.
        mac, mac_small = tile(full, 824, 0.86), tile(simple, 880, 0.95)
        web, web_small = tile(full, 984, 0.86), tile(simple, 1000, 0.95)

        def at(px: int, big: Image.Image, small: Image.Image) -> Image.Image:
            if px == 16:
                return icon16()
            return (big if px > 48 else small).resize((px, px), Image.LANCZOS)

        iconset = Path(tmp) / "icon.iconset"
        iconset.mkdir()
        for pt in (16, 32, 128, 256, 512):
            at(pt, mac, mac_small).save(iconset / f"icon_{pt}x{pt}.png")
            at(pt * 2, mac, mac_small).save(iconset / f"icon_{pt}x{pt}@2x.png")
        icns = DESKTOP / "icons" / "icon.icns"
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", icns], check=True)

        sizes = [at(px, web, web_small) for px in (256, 128, 64, 48, 32, 16)]
        sizes[0].save(DESKTOP / "icons" / "icon.png", optimize=True)
        sizes[0].save(DESKTOP / "icons" / "icon.ico", append_images=sizes[1:], sizes=[im.size for im in sizes])

        for px in (32, 192, 512):
            name = "favicon-32.png" if px == 32 else f"icon-{px}.png"
            at(px, web, web_small).save(PUBLIC / name, optimize=True)
        # Full bleed: the system cuts these. The maskable safe zone is 80% wide.
        for name, px, k in (("maskable-512.png", 512, 0.72), ("apple-touch-icon.png", 180, 0.86)):
            im = with_mascot(full, 1024, 1024 * k).convert("RGB")
            im.resize((px, px), Image.LANCZOS).save(PUBLIC / name, optimize=True)

        buf = io.BytesIO()
        full.crop(full.getchannel("A").getbbox()).resize((round(360 * 0.82), 360), Image.LANCZOS).save(buf, "WEBP", quality=90)
        uri = "data:image/webp;base64," + base64.b64encode(buf.getvalue()).decode()
        splash = DESKTOP / "src" / "splash.html"
        html, n = re.subn(r"data:image/[a-z]+;base64,[A-Za-z0-9+/=]+", uri, splash.read_text())
        assert n == 1, "splash.html must hold exactly one inline picture"
        splash.write_text(html)


# The dashboard draws on twos: every second frame of the 24 fps loops.
STATES = ["idle", "thinking", "writing", "working", "waiting", "done", "error", "quota", "offline"]
# The moment that stands for each state when nothing moves, 0..1 of its loop.
STILL = [0.0, 0.2, 0.06, 0.03, 0.1, 0.88, 0.4, 0.42, 0.2]
CELL, COLS, RENDER = 240, 8, 400


def sheets(frames: Path) -> None:
    """`frames` may already hold <state>/f####.png; missing loops are rendered."""
    INK_DIR.mkdir(parents=True, exist_ok=True)
    # One picture per state, cut close: large for exports, small for rows and headers.
    poster = Image.new("RGBA", (512 * 3, 512 * 3))
    stills = Image.new("RGBA", (128 * len(STATES), 128))
    with tempfile.TemporaryDirectory() as tmp:
        for i, name in enumerate(STATES):
            blender(f"{tmp}/{name}.png", name, "800", "24", str(STILL[i]))
            im = Image.open(f"{tmp}/{name}.png").convert("RGBA")
            x0, y0, x1, y1 = im.getchannel("A").getbbox()
            side = max(x1 - x0, y1 - y0) + 8
            x, y = (x0 + x1 - side) // 2, (y0 + y1 - side) // 2
            im = im.crop((x, y, x + side, y + side))
            poster.paste(im.resize((512, 512), Image.LANCZOS), (512 * (i % 3), 512 * (i // 3)))
            stills.paste(im.resize((128, 128), Image.LANCZOS), (128 * i, 0))
    poster.save(INK_DIR / "poster.webp", quality=84, alpha_quality=90, method=6)
    stills.save(INK_DIR / "stills.webp", quality=90, method=6)

    for name in [*STATES, "look"]:
        if not list((frames / name).glob("f*.png")):
            blender(str(frames / name), name, str(RENDER), "16", "all")
        files = sorted((frames / name).glob("f*.png"))
        if name != "look":
            files = files[::2]
        cols = 7 if name == "look" else COLS
        sheet = Image.new("RGBA", (CELL * cols, CELL * -(-len(files) // cols)))
        for i, f in enumerate(files):
            cell = Image.open(f).convert("RGBA").resize((CELL, CELL), Image.LANCZOS)
            sheet.paste(cell, (CELL * (i % cols), CELL * (i // cols)))
        sheet.save(INK_DIR / f"{name}.webp", quality=80, alpha_quality=85, method=6)
        print(name, len(files), "frames")


CREW_DIR = ROOT / "dashboard" / "src" / "mascot" / "fellows"
CREW = ["sage", "wren", "rook", "grak", "pip", "nib"]
MOODS = ["idle", "blink", "thinking", "working", "waiting", "done", "tired", "error", "asleep"]
CREW_CELL = 256


def crew(frames: Path) -> None:
    """One sheet each: moods across; the figure on top, its cloth below.

    The cloth row is grey: brightness is the tone, opacity is how much of the pixel is
    cloth. The app dyes it (dashboard/src/mascot/fellows/sprites.ts).
    """
    CREW_DIR.mkdir(parents=True, exist_ok=True)
    for who in CREW:
        if not (frames / who / "idle.png").exists():
            blender(str(frames / who), who, script="crew.py")
        sheet = Image.new("RGBA", (CREW_CELL * len(MOODS), CREW_CELL * 2))
        for i, mood in enumerate(MOODS):
            cell = Image.open(frames / who / f"{mood}.png").convert("RGBA")
            sheet.paste(cell.resize((CREW_CELL, CREW_CELL), Image.LANCZOS), (CREW_CELL * i, 0))
            tint = np.asarray(Image.open(frames / who / f"{mood}-tint.png").convert("RGBA"), float)
            much, tone = tint[..., 0], tint[..., 1]
            cloth = np.zeros_like(tint)
            cloth[..., :3] = np.where(much > 0, tone / np.maximum(much, 1) * 255, 0)[..., None]
            cloth[..., 3] = much * tint[..., 3] / 255
            grey = Image.fromarray(np.uint8(np.clip(cloth, 0, 255))).resize((CREW_CELL, CREW_CELL), Image.LANCZOS)
            sheet.paste(grey, (CREW_CELL * i, CREW_CELL))
        sheet.save(CREW_DIR / f"{who}.webp", quality=84, alpha_quality=92, method=6)
        print(who, "ready")


def media() -> None:
    """docs/media/mascot.gif for the README, from the sheets: six seconds that loop."""
    shown = [("thinking", 36), ("working", 24), ("waiting", 36), ("done", 30)]
    n, w, pad = 72, 180, 14
    names = {"thinking": "thinking", "working": "working", "waiting": "needs you", "done": "done"}
    font = ImageFont.load_default(size=17)
    art = {name: Image.open(INK_DIR / f"{name}.webp").convert("RGBA") for name, _ in shown}
    frames = []
    for i in range(n):
        im = Image.new("RGB", (w * len(shown), w + 44), (27, 18, 48))
        for k, (name, count) in enumerate(shown):
            # The jump lasts 30 drawings: hold its last one so all four loop together.
            f = min(i % 36, count - 1) if name == "done" else i % count
            x, y = CELL * (f % COLS), CELL * (f // COLS)
            cell = art[name].crop((x, y, x + CELL, y + CELL)).resize((w - pad, w - pad), Image.LANCZOS)
            im.paste(cell, (w * k + pad // 2, 10), cell)
            ImageDraw.Draw(im).text((w * k + w // 2, w + 22), names[name], (226, 214, 255), font=font, anchor="mm")
        frames.append(im)
    # The small stones carry the colour of the state: enlarge that band, so the
    # palette keeps their pink and blue.
    wide, tall = frames[0].size
    strip = Image.new("RGB", (wide, tall * 6 + 260 * 6))
    for k in range(6):
        strip.paste(frames[k * 12], (0, tall * k))
        for m in (1, 2, 3):
            band = frames[k * 12].crop((w * m + 60, 20, w * m + 120, 72)).resize((wide // 3, 260))
            strip.paste(band, (wide // 3 * (m - 1), tall * 6 + 260 * k))
    palette = strip.quantize(224, method=Image.Quantize.MEDIANCUT)
    flat = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in frames]
    MEDIA.mkdir(parents=True, exist_ok=True)
    flat[0].save(MEDIA / "mascot.gif", save_all=True, append_images=flat[1:], duration=80, loop=0, optimize=True)


if __name__ == "__main__":
    if sys.argv[1:2] in (["sheets"], ["crew"]):
        job = sheets if sys.argv[1] == "sheets" else crew
        if len(sys.argv) > 2:
            job(Path(sys.argv[2]))
        else:
            with tempfile.TemporaryDirectory() as tmp:
                job(Path(tmp))
    elif sys.argv[1:2] == ["media"]:
        media()
    else:
        icons()
