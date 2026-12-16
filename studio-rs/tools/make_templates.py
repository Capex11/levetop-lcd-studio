"""Generate LCD Studio template designs (templates/<id>.json).

Positions are computed from the real font metrics (Pillow, same rules as the Studio's digit cells),
so values and clocks can be centred exactly on the round 480x480 screen.

usage: python tools/make_templates.py            (writes the templates listed in TEMPLATES below)
"""
import json
from pathlib import Path

from PIL import ImageFont

OUT = Path(__file__).resolve().parent.parent / "templates"
FONTS = Path("C:/Windows/Fonts")
C = 240


# ------------------------------------------------------------------ metrics (mirror render.rs GlyphSet)
def font(file, size, weight=None):
    f = ImageFont.truetype(str(FONTS / file), size)
    if weight:
        try:
            f.set_variation_by_name(weight)
        except Exception:
            pass
    return f


def cells(spec):
    f = font(spec["file"], spec["size"], spec.get("weight"))
    boxes = [f.getbbox(d) for d in "0123456789"]
    cw = max(round(f.getlength(d)) for d in "0123456789") + 2
    ch = max(b[3] for b in boxes) - min(b[1] for b in boxes) + 4
    colw = round(f.getlength(":")) + 6
    am = font(spec["file"], max(9, int(spec["size"] * 0.42)), spec.get("weight"))
    mark_w = max(round(am.getlength(w)) + 2 for w in ("AM", "PM"))
    return cw, ch, colw, mark_w


def unit_w(unit, size):
    return round(font("bahnschrift.ttf", size, "SemiBold").getlength(unit)) + 5 if unit else 0


# ------------------------------------------------------------------ elements
def fontspec(file, size, color, weight=None):
    return {"file": file, "weight": weight, "size": size, "color": color}


def text(t, x, y, size, color, file="bahnschrift.ttf", weight="SemiBold", anchor="ms", spacing=0):
    return {"type": "text", "text": t, "x": x, "y": y, "size": size, "color": color, "file": file, "weight": weight,
            "anchor": anchor, "spacing": spacing}


def rect(x, y, w, h, color, radius=0, width=0):
    return {"type": "shape", "kind": "rect", "x": x, "y": y, "w": w, "h": h, "color": color, "width": width, "radius": radius,
            "start": 0, "end": 360}


def ring(x, y, w, h, color, width, kind="ring", start=0, end=360):
    return {"type": "shape", "kind": kind, "x": x, "y": y, "w": w, "h": h, "color": color, "width": width, "radius": 0,
            "start": start, "end": end}


def ellipse(x, y, w, h, color):
    return {"type": "shape", "kind": "ellipse", "x": x, "y": y, "w": w, "h": h, "color": color, "width": 0, "radius": 0,
            "start": 0, "end": 360}


def bar(stat, x, y, w, h, color, color2, track, mx=100):
    return {"type": "bar", "stat": stat, "x": x, "y": y, "w": w, "h": h, "color": color, "color2": color2, "track": track, "max": mx}


class Design:
    def __init__(self, name):
        self.name, self.fonts, self.pages = name, {}, []

    def font(self, fid, file, size, color, weight=None):
        self.fonts[fid] = fontspec(file, size, color, weight)
        return fid

    def page(self, name, color, color2, style, preset, accent=None):
        bg = {"type": "gradient", "color": color, "color2": color2, "style": style, "preset": preset}
        if accent:
            bg["accent"] = accent
        self.pages.append({"name": name, "background": bg, "elements": []})
        return self

    def add(self, *els):
        self.pages[-1]["elements"].extend(els)
        return self

    def value(self, stat, fid, cx, cy, digits, unit="", unit_size=20, unit_color="#ffffff", decimals=0, align="center"):
        """A value centred (number + unit) on cx, vertically centred on cy."""
        cw, ch, _, _ = cells(self.fonts[fid])
        gap = max(cw // 3, 5) if decimals else 0
        num_w = digits * cw + (digits - 1) + gap
        total = num_w + unit_w(unit, unit_size)
        left = {"center": cx - total // 2, "left": cx, "right": cx - total}[align]
        self.add({"type": "value", "stat": stat, "font": fid, "x": left + num_w, "y": cy - ch // 2, "digits": digits,
                  "decimals": decimals, "zero_pad": False, "unit": unit, "unit_size": unit_size, "unit_color": unit_color,
                  "well": False})
        return self

    def clock(self, fid, cx, cy, hours="24"):
        cw, ch, colw, mark_w = cells(self.fonts[fid])
        w = 4 * cw + colw + (4 + mark_w if hours == "12" else 0)
        self.add({"type": "clock", "font": fid, "x": cx - w // 2, "y": cy - ch // 2, "hours": hours})
        return self

    def json(self):
        return {"name": self.name, "fonts": self.fonts, "pages": self.pages, "settings": {"brightness": 63, "rotate_seconds": 0}}


# ------------------------------------------------------------------ Hellfire (original fire-and-metal art)
RED, HOT, BONE, STEEL = "#ff2e17", "#ffb347", "#d8c6a8", "#3b3530"


def inferno():
    d = Design("Inferno HUD")
    d.font("clock", "impact.ttf", 58, RED)
    d.font("big", "impact.ttf", 92, HOT)
    d.font("hud", "impact.ttf", 40, RED)
    d.page("Inferno", "#160404", "#000000", "linear", "hellfire")
    d.clock("clock", C, 82)
    d.add(text("CORE HEAT", C, 150, 20, BONE, "impact.ttf", None, spacing=5))
    d.value("gpu_temp", "big", C, 205, 3, "°C", 30, HOT)
    # the status panel: bevelled gunmetal with three readouts
    d.add(rect(52, 292, 376, 104, "#1a1714", radius=8),
          rect(56, 296, 368, 96, STEEL, radius=6),
          rect(56, 296, 368, 96, "#6f665b", radius=6, width=3),
          rect(178, 300, 4, 88, "#1a1714"), rect(298, 300, 4, 88, "#1a1714"))
    for cx, label, stat in ((117, "CPU", "cpu"), (240, "GPU", "gpu"), (363, "RAM", "ram")):
        d.add(text(label, cx, 322, 18, BONE, "impact.ttf", None, spacing=3))
        d.value(stat, "hud", cx, 356, 3, "%", 18, RED)
    return d


def hellgate():
    d = Design("Hell Gate")
    d.font("clock", "impact.ttf", 34, HOT)
    d.font("big", "impact.ttf", 108, RED)
    d.font("small", "impact.ttf", 34, HOT)
    d.page("Hell Gate", "#1c0a06", "#040101", "radial", "lava")
    d.add(ellipse(76, 76, 328, 328, "#0b0302"),
          ring(70, 70, 340, 340, "#ff5a14", 7),
          ring(88, 88, 304, 304, "#6e1606", 2))
    d.clock("clock", C, 126)
    d.add(text("CPU", C, 182, 22, BONE, "impact.ttf", None, spacing=6))
    d.value("cpu", "big", C, 244, 3, "%", 34, RED)
    d.value("gpu", "small", 190, 330, 3, "%", 18, HOT)
    d.value("gpu_temp", "small", 292, 330, 3, "°C", 18, HOT)
    d.add(text("GPU", 190, 368, 15, BONE, "impact.ttf", None, spacing=3),
          text("HEAT", 292, 368, 15, BONE, "impact.ttf", None, spacing=3))
    return d


def lava_core():
    d = Design("Lava Core")
    d.font("clock", "impact.ttf", 40, HOT)
    d.font("big", "impact.ttf", 84, "#ffd24a")
    d.font("pct", "impact.ttf", 26, HOT)
    d.page("Lava Core", "#1a0c08", "#050202", "radial", "lava")
    d.add(rect(166, 50, 148, 58, "#0d0503", radius=16), rect(166, 50, 148, 58, "#ff5a14", radius=16, width=2))
    d.clock("clock", C, 79)
    d.add(rect(64, 128, 352, 238, "#0d0503", radius=22), rect(64, 128, 352, 238, "#ff5a14", radius=22, width=3))
    d.add(text("GPU CORE", C, 168, 20, BONE, "impact.ttf", None, spacing=6))
    d.value("gpu_temp", "big", C, 218, 3, "°C", 28, HOT)
    for y, label, stat in ((288, "CPU", "cpu"), (328, "GPU", "gpu")):
        d.add(text(label, 96, y + 7, 18, BONE, "impact.ttf", None, anchor="lm", spacing=2),
              bar(stat, 140, y, 170, 14, "#ff3a12", "#ffd24a", "#2a0e06"))
        d.value(stat, "pct", 384, y + 7, 3, "%", 14, HOT, align="right")
    return d


def bunker():
    d = Design("Bunker")
    amber, label = "#ffb000", "#9a937f"
    d.font("clock", "impact.ttf", 42, amber)
    d.font("val", "impact.ttf", 40, amber)
    d.font("net", "impact.ttf", 30, amber)
    d.page("Bunker", "#4c4842", "#34312c", "radial", "bunker", "#f2b705")

    def window(x, y, w, h):
        d.add(rect(x - 3, y - 3, w + 6, h + 6, "#24221e", radius=8), rect(x, y, w, h, "#0b0d09", radius=6))

    window(150, 76, 180, 58)
    d.clock("clock", C, 105)
    for (x, y, title, stat, unit) in ((72, 160, "CPU", "cpu", "%"), (252, 160, "GPU", "gpu", "%"),
                                      (72, 258, "RAM", "ram", "%"), (252, 258, "TEMP", "gpu_temp", "°C")):
        window(x, y, 156, 80)
        d.add(text(title, x + 10, y + 20, 15, label, "impact.ttf", None, anchor="ls", spacing=2))
        d.value(stat, "val", x + 146, y + 50, 3, unit, 16, amber, align="right")
    window(150, 352, 180, 56)
    d.add(text("NET ↓", 162, 386, 15, label, "impact.ttf", None, anchor="lm", spacing=1))
    d.value("net_down_mbs", "net", 318, 380, 3, "MB/s", 12, amber, decimals=1, align="right")
    return d


def ember():
    d = Design("Ember Clock")
    d.font("clock", "impact.ttf", 104, RED)
    d.font("date", "impact.ttf", 36, HOT)
    d.font("small", "impact.ttf", 30, HOT)
    d.page("Ember", "#160606", "#000000", "radial", "embers", "#ff6a20")
    d.clock("clock", C, 190, hours="12")
    d.value("date_d", "date", 212, 272, 2, "", align="right")
    d.add(text("/", C, 286, 34, BONE, "impact.ttf", None))
    d.value("date_mo", "date", 268, 272, 2, "", align="left")
    d.add(rect(140, 322, 200, 2, "#5a1a0a"))
    d.value("cpu", "small", 190, 358, 3, "%", 14, RED)
    d.value("gpu_temp", "small", 292, 358, 3, "°C", 14, RED)
    d.add(text("CPU", 190, 392, 14, BONE, "impact.ttf", None, spacing=3),
          text("GPU", 292, 392, 14, BONE, "impact.ttf", None, spacing=3))
    return d


# ------------------------------------------------------------------ Themes
def synthwave():
    d = Design("Synthwave")
    d.font("clock", "bahnschrift.ttf", 62, "#ffffff", "Bold")
    d.font("val", "bahnschrift.ttf", 40, "#ffffff", "Bold")
    d.page("Synthwave", "#14052e", "#ff3d7f", "linear", "synthwave", "#ffb020")
    d.clock("clock", C, 86)
    for cx, label, stat in ((150, "CPU", "cpu"), (330, "GPU", "gpu")):
        d.add(text(label, cx, 340, 16, "#3df2ff", spacing=6))
        d.value(stat, "val", cx, 374, 3, "%", 20, "#3df2ff")
    return d


def aurora():
    d = Design("Aurora")
    d.font("clock", "bahnschrift.ttf", 96, "#f2fff9", "Light")
    d.font("val", "bahnschrift.ttf", 30, "#f2fff9", "SemiLight")
    d.page("Aurora", "#03101c", "#000000", "radial", "aurora", "#3dffb0")
    d.clock("clock", C, 214)
    for cx, label, stat in ((150, "CPU", "cpu"), (240, "GPU", "gpu"), (330, "RAM", "ram")):
        d.value(stat, "val", cx, 318, 3, "%", 14, "#9effd8")
        d.add(text(label, cx, 352, 13, "#9effd8", spacing=5))
    return d


def carbon():
    d = Design("Carbon")
    red = "#ff3030"
    d.font("big", "bahnschrift.ttf", 100, "#ffffff", "Bold")
    d.font("small", "bahnschrift.ttf", 28, "#ffffff", "SemiBold")
    d.font("clock", "bahnschrift.ttf", 28, "#c8ccd4", "SemiBold")
    d.page("Carbon", "#2a2c31", "#2a2c31", "solid", "carbon")
    d.add(ring(40, 40, 400, 400, "#3a3d44", 18, "arc", 135, 405),
          ring(40, 40, 400, 400, red, 18, "arc", 350, 405))
    for i in range(11):  # tick marks drawn as short arcs
        a = 135 + i * 27
        d.add(ring(64, 64, 352, 352, "#c8ccd4", 10, "arc", a - 0.8, a + 0.8))
    d.add(text("CPU LOAD", C, 168, 18, red, spacing=6))
    d.value("cpu", "big", C, 228, 3, "%", 30, red)
    d.add(bar("cpu", 150, 292, 180, 10, "#ffffff", red, "#3a3d44"))
    d.value("cpu_ghz", "small", 186, 336, 3, "GHz", 13, "#c8ccd4", decimals=1)
    d.value("gpu_temp", "small", 300, 336, 3, "°C", 13, "#c8ccd4")
    d.clock("clock", C, 400)
    return d


TEMPLATES = {"inferno": inferno, "hellgate": hellgate, "lavacore": lava_core, "bunker": bunker, "ember": ember,
             "synthwave": synthwave, "aurora": aurora, "carbon": carbon}

if __name__ == "__main__":
    for tid, make in TEMPLATES.items():
        (OUT / f"{tid}.json").write_text(json.dumps(make().json(), indent=1, ensure_ascii=False), encoding="utf-8")
        print("wrote", tid)
