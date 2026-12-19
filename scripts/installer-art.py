# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy==2.3.5", "pillow==11.3.0"]
# ///
"""Draws the installer art from the brand: the macOS disk image background
and the Windows installer bitmaps.

    uv run scripts/installer-art.py

The look is Lit Glass (DESIGN.md): matte black device slabs, greys only, and
one running screen as the only colour. Depth comes from light, shadow and a
gloss floor, never from lines. Shapes are drawn at 4x and scaled down; light
and shadow are float layers, dithered once at the end so gradients do not
band. Every image is the same on every run.

Outputs, all committed:
  packaging/macos/dmg-background.png, dmg-background@2x.png   660x440 points
  packaging/windows/nsis-header.bmp    150x57   NSIS page header, top left
  packaging/windows/nsis-sidebar.bmp   164x314  NSIS welcome and finish pages
  packaging/windows/wix-banner.bmp     493x58   MSI page banner
  packaging/windows/wix-dialog.bmp     493x312  MSI welcome and finish pages

The disk image layout in packaging/macos/dmg-settings.py places the icons on
this art: change both together. Finder draws the icon labels black in light
mode and white in dark mode, so the floor under them is a mid grey that keeps
both legible. The script stops if that contrast drops.
"""

import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
GEOMETRY = json.loads((ROOT / "src/components/icons/logo-geometry.json").read_text())
FONT = ROOT / "src/app/fonts/Technor-400.woff2"

SS = 4  # supersampling factor for shapes

INK = 237  # ink, dark theme
WHITE = 255  # panel-light, the Windows page face


class Canvas:
    """A float RGB picture measured in points, `scale` pixels per point."""

    def __init__(self, width, height, scale=1, tone=0.0):
        self.width, self.height, self.scale = width, height, scale
        rows, cols = height * scale, width * scale
        self.rgb = np.full((rows, cols, 3), tone, np.float32)
        ys, xs = np.mgrid[0:rows, 0:cols].astype(np.float32)
        self.x = (xs + 0.5) / scale
        self.y = (ys + 0.5) / scale

    def mask(self, draw):
        """Coverage of what `draw(ImageDraw, k)` paints, with k pixels a point."""
        k = self.scale * SS
        big = Image.new("L", (self.width * k, self.height * k), 0)
        draw(ImageDraw.Draw(big), k)
        small = big.resize((self.width * self.scale, self.height * self.scale), Image.BOX)
        return np.asarray(small, np.float32) / 255

    def paint(self, color, alpha):
        self.rgb = over(self.rgb, color, alpha)

    def layer(self, layer):
        self.rgb = self.rgb * (1 - layer.alpha[..., None]) + layer.rgb

    def image(self, seed):
        # Triangular dither of one level hides the 8-bit steps of slow ramps.
        rng = np.random.default_rng(seed)
        noise = rng.random(self.rgb.shape[:2]) - rng.random(self.rgb.shape[:2])
        pixels = np.rint(self.rgb + noise[..., None].astype(np.float32))
        return Image.fromarray(np.clip(pixels, 0, 255).astype(np.uint8))


class Layer:
    """A premultiplied RGBA layer the size of a canvas."""

    def __init__(self, canvas):
        self.rgb = np.zeros_like(canvas.rgb)
        self.alpha = np.zeros(canvas.rgb.shape[:2], np.float32)

    def paint(self, color, alpha):
        self.rgb = over(self.rgb, color, alpha)
        self.alpha = self.alpha * (1 - alpha) + alpha


def over(rgb, color, alpha):
    color = np.asarray(color, np.float32)
    if color.ndim == 2:
        color = color[..., None]
    a = alpha[..., None]
    return rgb * (1 - a) + color * a


def smooth(edge0, edge1, value):
    t = np.clip((value - edge0) / (edge1 - edge0), 0, 1)
    return t * t * (3 - 2 * t)


def ramp(value, stops):
    """A smooth curve through (position, level) stops, flat outside them."""
    out = np.full_like(value, stops[0][1])
    for (p0, v0), (p1, v1) in zip(stops, stops[1:]):
        out += (v1 - v0) * smooth(p0, p1, value)
    return out


def blur(a, sigma):
    """Gaussian blur of `sigma` pixels: three box passes on each axis."""
    radius = int(np.sqrt(12 * sigma**2 / 3 + 1)) // 2
    if radius < 1:
        return a
    for axis in (0, 1):
        for _ in range(3):
            a = box_blur(a, radius, axis)
    return a


def box_blur(a, radius, axis):
    a = np.moveaxis(a, axis, 0)
    padded = np.concatenate([np.repeat(a[:1], radius + 1, 0), a, np.repeat(a[-1:], radius, 0)])
    total = np.cumsum(padded, 0, dtype=np.float64)
    width = 2 * radius + 1
    out = (total[width:] - total[:-width]) / width
    return np.moveaxis(out.astype(np.float32), 0, axis)


def luminance(level):
    """WCAG relative luminance of a grey level 0..255."""
    c = np.asarray(level, np.float64) / 255
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


# -- shapes -----------------------------------------------------------------


def rounded(canvas, box, radius):
    x0, y0, x1, y1 = box
    return canvas.mask(
        lambda d, k: d.rounded_rectangle((x0 * k, y0 * k, x1 * k, y1 * k), radius=radius * k, fill=255)
    )


def logo(canvas, center, height):
    """The mark: two offset rounded slabs, the overlap cut out (even-odd)."""
    unit = height / 28  # the mark is 28 units tall on its 32 grid
    left = center[0] - 21 * unit / 2 - 5.5 * unit
    top = center[1] - 28 * unit / 2 - 2 * unit
    a, b = (
        rounded(
            canvas,
            (
                left + s["x"] * unit,
                top + s["y"] * unit,
                left + (s["x"] + s["width"]) * unit,
                top + (s["y"] + s["height"]) * unit,
            ),
            s["radius"] * unit,
        )
        for s in GEOMETRY["slabs"]
    )
    return np.abs(a - b)


def wordmark(canvas, anchor, words, size, align="center"):
    """Technor, uppercase, 0.14em tracking. `anchor` is the cap-height middle."""

    def draw(d, k):
        font = ImageFont.truetype(str(FONT), round(size * k))
        spacing = 0.14 * size * k
        widths = [font.getlength(ch) for ch in words]
        total = sum(widths) + spacing * (len(words) - 1)
        _, cap_top, _, cap_bottom = font.getbbox("H")
        x = anchor[0] * k - (total / 2 if align == "center" else 0)
        y = anchor[1] * k - (cap_top + cap_bottom) / 2
        for ch, width in zip(words, widths):
            d.text((x, y), ch, font=font, fill=255)
            x += width + spacing

    return canvas.mask(draw)


def stroke(canvas, points, width):
    """A polyline with round caps and joins."""

    def draw(d, k):
        scaled = [(x * k, y * k) for x, y in points]
        d.line(scaled, fill=255, width=round(width * k), joint="curve")
        r = width * k / 2
        for x, y in scaled:
            d.ellipse((x - r, y - r, x + r, y + r), fill=255)

    return canvas.mask(draw)


def shifted(a, dx, dy):
    """`a` moved by whole pixels, empty where it came from."""
    out = np.zeros_like(a)
    h, w = a.shape[:2]
    out[max(dy, 0) : h + min(dy, 0), max(dx, 0) : w + min(dx, 0)] = a[
        max(-dy, 0) : h + min(-dy, 0), max(-dx, 0) : w + min(-dx, 0)
    ]
    return out


# -- devices ----------------------------------------------------------------

# The running screen: the dusk wallpaper of the README hero. The only colour.
DUSK_TOP = (44, 24, 72)
DUSK_MIDDLE = (14, 28, 70)
DUSK_BOTTOM = (6, 52, 78)
DUSK_BLOOMS = (  # centre (u, v as share of width and height), radius in widths
    ((0.18, 0.20), 0.62, (236, 110, 108), 0.92),
    ((0.70, 0.02), 0.50, (150, 62, 118), 0.70),
    ((1.02, 0.50), 0.62, (118, 90, 236), 0.88),
    ((0.38, 1.02), 0.80, (14, 150, 156), 0.95),
)


def dusk(canvas, box):
    x0, y0, x1, y1 = box
    width, height = x1 - x0, y1 - y0
    u = (canvas.x - x0) / width
    v = (canvas.y - y0) / height
    rgb = np.empty(canvas.rgb.shape, np.float32)
    for i in range(3):
        rgb[..., i] = ramp(v, [(0, DUSK_TOP[i]), (0.55, DUSK_MIDDLE[i]), (1, DUSK_BOTTOM[i])])
    for (cu, cv), radius, color, strength in DUSK_BLOOMS:
        d2 = (u - cu) ** 2 + ((v - cv) * height / width) ** 2
        rgb = over(rgb, color, strength * np.exp(-d2 / radius**2))
    return rgb


def slab(canvas, box, lit=False, fog=0.0, haze=0.0):
    """A device on a layer: matte frame lit from above, a rim of light on its
    top edge, and dark or lit glass with a soft sheen. `fog` mixes it into the
    `haze` level behind it."""
    layer = Layer(canvas)
    x0, y0, x1, y1 = box
    width = x1 - x0
    radius, bezel = 0.17 * width, max(0.05 * width, 1.2)
    outer = rounded(canvas, box, radius)
    layer.paint(ramp(canvas.y, [(y0, 38), (y1, 12)]), outer)
    rim = np.clip(outer - shifted(outer, 0, max(1, round(0.8 * canvas.scale))), 0, 1)
    layer.paint(150, rim * 0.7)
    glass_box = (x0 + bezel, y0 + bezel, x1 - bezel, y1 - bezel)
    glass = rounded(canvas, glass_box, radius - bezel)
    layer.paint(dusk(canvas, glass_box) if lit else 5, glass)
    # Sheen: the upper left of the glass catches the light.
    u = (canvas.x - x0) / width
    v = (canvas.y - y0) / width
    sheen = 1 - smooth(-0.1, 0.35, u + 0.55 * v - 0.55)
    layer.paint(255, glass * sheen * (0.07 if lit else 0.05))
    if fog:
        layer.rgb = layer.rgb * (1 - fog) + haze * fog * layer.alpha[..., None]
    return layer


def reflect(canvas, layer, base, strength, length, softness=1.2):
    """Mirror `layer` in a gloss floor at y = `base` points."""
    k = canvas.scale
    b, n = round(base * k), round(length * k)
    rows = np.arange(b, min(b + n, canvas.rgb.shape[0]))
    source = 2 * b - 1 - rows
    fade = (strength * (1 - (rows - b) / n) ** 2).astype(np.float32)
    mirror = Layer(canvas)
    mirror.rgb[rows] = layer.rgb[source] * fade[:, None, None]
    mirror.alpha[rows] = layer.alpha[source] * fade[:, None]
    mirror.rgb = blur(mirror.rgb, softness * k)
    mirror.alpha = blur(mirror.alpha, softness * k)
    canvas.layer(mirror)


def contact(canvas, center, rx, ry, depth):
    """A soft shadow where something meets the floor."""
    cx, cy = center
    canvas.paint(0, depth * np.exp(-(((canvas.x - cx) / rx) ** 2) - ((canvas.y - cy) / ry) ** 2))


def standing(canvas, box, lit=False, fog=0.0, haze=0.0, gloss=0.3):
    """A device standing on the floor: contact shadow, reflection, device."""
    x0, _, x1, y1 = box
    contact(canvas, ((x0 + x1) / 2, y1), (x1 - x0) * 0.62, 2.5, 0.75)
    layer = slab(canvas, box, lit, fog, haze)
    reflect(canvas, layer, y1, gloss, (y1 - box[1]) * 0.5)
    canvas.layer(layer)
    return layer


def pair(canvas, origin, width, height, gloss, haze):
    """The logo made real: two slabs offset as in the mark, standing on the
    floor. The back one is dark glass, the front one lit and casting a shadow
    on the back one."""
    ox, oy = origin
    unit_x, unit_y = width / 13, height / 21  # a logo slab is 13 x 21 units
    back = (ox, oy, ox + width, oy + height)
    front = (ox + 8 * unit_x, oy + 7 * unit_y, ox + 8 * unit_x + width, oy + 7 * unit_y + height)
    back_layer = standing(canvas, back, fog=0.12, haze=haze, gloss=gloss)
    k = canvas.scale
    cast = blur(shifted(rounded(canvas, front, 0.17 * width), round(-3 * k), round(-1 * k)), 3 * k)
    canvas.paint(0, cast * back_layer.alpha * 0.6)
    standing(canvas, front, lit=True, gloss=gloss)


# -- macOS disk image -------------------------------------------------------

# Icon centres in dmg-settings.py. Finder draws the icons (128 points) and
# their labels; the art draws the rest. Finder on macOS 26 shows only the top
# 400 points, so everything that matters is above that.
DMG_SIZE = (660, 440)
DMG_APP = (170, 244)
DMG_APPLICATIONS = (490, 244)
DMG_HORIZON = 134  # where the fleet stands
FLOOR = 117  # the lit floor: a mid grey for black and for white labels
# Where Finder writes a label under a 128-point icon at 13 points.
LABEL_TOP, LABEL_BOTTOM, LABEL_HALF_WIDTH = 66, 90, 50
FLEET = (  # dark glass, back to front: centre x, base y, height, fog
    (196, DMG_HORIZON - 7, 80, 0.62),
    (464, DMG_HORIZON - 7, 80, 0.62),
    (259, DMG_HORIZON - 3, 98, 0.34),
    (401, DMG_HORIZON - 3, 98, 0.34),
)
LEAD = (330, DMG_HORIZON + 2, 118)  # the running device in front: lit glass
PHONE = 0.48  # width over height


def dmg_floor(canvas):
    """One sweep: black at the back, lit where the icons stand."""
    x, y = canvas.x, canvas.y
    depth = ramp(y, [(0, 0.03), (DMG_HORIZON - 30, 0.08), (DMG_HORIZON + 90, 1.0), (346, 1.0), (440, 0.32)])
    side = ramp(np.abs(x - 330), [(215, 1.0), (360, 0.5)])
    pool = np.exp(-(((x - 330) / 150) ** 2) - ((y - DMG_APP[1]) / 70) ** 2)
    level = FLOOR * depth * side + 10 * pool * depth
    canvas.rgb[:] = level[..., None]


def dmg_background(scale):
    width, height = DMG_SIZE
    canvas = Canvas(width, height, scale)
    dmg_floor(canvas)
    for cx, base, h, fog in FLEET:
        w = h * PHONE
        standing(canvas, (cx - w / 2, base - h, cx + w / 2, base), fog=fog, haze=12, gloss=0.22)
    cx, base, h = LEAD
    w = h * PHONE
    standing(canvas, (cx - w / 2, base - h, cx + w / 2, base), lit=True, gloss=0.45)
    # The icons stand on the floor too.
    for cx, cy in (DMG_APP, DMG_APPLICATIONS):
        contact(canvas, (cx, cy + 52), 46, 4, 0.32)
    # The way to Applications, with its shadow on the floor.
    y = DMG_APP[1]
    start, end = DMG_APP[0] + 84, DMG_APPLICATIONS[0] - 84
    arrow = stroke(canvas, [(start, y), (end, y)], 2) + stroke(
        canvas, [(end - 9, y - 9), (end, y), (end - 9, y + 9)], 2
    )
    arrow = np.clip(arrow, 0, 1)
    canvas.paint(0, blur(shifted(arrow, 0, round(2 * scale)), 2 * scale) * 0.35)
    canvas.paint(INK, arrow)
    check_labels(canvas)
    return canvas.image(seed=scale)


def check_labels(canvas):
    """Black and white label text both keep 4:1 contrast on the floor."""
    for cx, cy in (DMG_APP, DMG_APPLICATIONS):
        zone = (
            (np.abs(canvas.x - cx) <= LABEL_HALF_WIDTH)
            & (canvas.y >= cy + LABEL_TOP)
            & (canvas.y <= cy + LABEL_BOTTOM)
        )
        lum = luminance(canvas.rgb[zone].mean(axis=1))
        black = (lum.min() + 0.05) / 0.05
        white = 1.05 / (lum.max() + 0.05)
        if min(black, white) < 4:
            raise SystemExit(f"label contrast at {cx},{cy}: black {black:.2f}, white {white:.2f}")


# -- Windows installers -----------------------------------------------------


def stage_panel(width, height):
    """The black panel of the welcome and finish pages: the wordmark over the
    two slabs of the mark, standing on a dimly lit gloss floor."""
    canvas = Canvas(width, height)
    x, y = canvas.x, canvas.y
    base = height - 50
    depth = ramp(y, [(0, 0.0), (base - 90, 0.05), (base + 6, 1.0), (height, 0.55)])
    side = np.exp(-(((x - width / 2) / (width * 0.62)) ** 2))
    canvas.rgb[:] = (46 * depth * side)[..., None]
    slab_w, slab_h = 62, 128
    span_w = slab_w * 21 / 13
    origin = ((width - span_w) / 2, base - slab_h * 28 / 21)
    pair(canvas, origin, slab_w, slab_h, gloss=0.4, haze=6)
    canvas.paint(INK, wordmark(canvas, (width / 2, 42), "EMUFLEET", 11))
    return canvas


def tile(canvas, center, size):
    """The app icon on a white band: the black plate with the mark, a lip of
    light on its top edge, and a soft shadow under it."""
    cx, cy = center
    box = (cx - size / 2, cy - size / 2, cx + size / 2, cy + size / 2)
    radius = 0.225 * size  # the plate and mark of src-tauri/icons
    plate = rounded(canvas, box, radius)
    k = canvas.scale
    canvas.paint(0, blur(shifted(plate, 0, round(0.06 * size * k)), 0.08 * size * k) * 0.3)
    canvas.paint(ramp(canvas.y, [(box[1], 30), (box[3], 9)]), plate)
    lip = np.clip(plate - shifted(plate, 0, max(1, round(0.6 * k))), 0, 1)
    canvas.paint(120, lip * 0.6)
    canvas.paint(242, logo(canvas, center, 0.578 * size))  # 17/32 of 1024 on 824


def nsis_header():
    # Tauri's NSIS template puts the header image at the left of the white
    # header band; the page title and subtitle sit to its right.
    canvas = Canvas(150, 57, tone=WHITE)
    tile(canvas, (34, 28.5), 34)
    canvas.paint(22, wordmark(canvas, (62, 28.5), "EMUFLEET", 10, align="left"))
    return canvas.image(seed=12)


def nsis_sidebar():
    return stage_panel(164, 314).image(seed=11)


def wix_banner():
    # The MSI banner: a black title and description over its left side.
    canvas = Canvas(493, 58, tone=WHITE)
    tile(canvas, (493 - 37, 29), 36)
    return canvas.image(seed=13)


def wix_dialog():
    # The left 164 points are the panel; the MSI text sits on the white rest.
    canvas = Canvas(493, 312, tone=WHITE)
    canvas.rgb[:, :164] = stage_panel(164, 312).rgb
    return canvas.image(seed=14)


def main():
    macos = ROOT / "packaging/macos"
    windows = ROOT / "packaging/windows"
    macos.mkdir(parents=True, exist_ok=True)
    windows.mkdir(parents=True, exist_ok=True)
    dmg_background(1).save(macos / "dmg-background.png", optimize=True)
    dmg_background(2).save(macos / "dmg-background@2x.png", optimize=True)
    # NSIS and WiX read 24-bit bitmaps without alpha.
    nsis_header().save(windows / "nsis-header.bmp")
    nsis_sidebar().save(windows / "nsis-sidebar.bmp")
    wix_banner().save(windows / "wix-banner.bmp")
    wix_dialog().save(windows / "wix-dialog.bmp")
    print("Drew the disk image background and four installer bitmaps.")


if __name__ == "__main__":
    main()
