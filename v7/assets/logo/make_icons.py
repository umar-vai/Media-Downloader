"""Draws the app icon (the "Waveform" logo) at every size Windows asks for.

Run from v7/: python assets/logo/make_icons.py
Writes assets/mdm-{16,32,48,256}.png, assets/mdm.ico and extension/icon.png.
Small sizes (24 px and under) get five bars instead of seven, set on whole pixels, so they stay
bars instead of turning into a comb.
"""
from PIL import Image, ImageDraw

BG = (11, 31, 23, 255)      # #0B1F17
BAR = (154, 230, 110, 255)  # #9AE66E
SS = 8                      # supersampling


def full(px):
    """The design on a 256 grid: seven bars coming to a point, a base line under them."""
    s = px * SS / 256
    im = Image.new("RGBA", (px * SS, px * SS), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([0, 0, px * SS - 1, px * SS - 1], radius=58 * s, fill=BG)
    for k, h in [(-3, 40), (-2, 72), (-1, 104), (0, 136), (1, 104), (2, 72), (3, 40)]:
        x = 128 + k * 26 - 9
        d.rounded_rectangle([x * s, 44 * s, (x + 18) * s, (44 + h) * s], radius=9 * s, fill=BAR)
    d.rounded_rectangle([56 * s, 200 * s, 200 * s, 218 * s], radius=9 * s, fill=BAR)
    return im.resize((px, px), Image.LANCZOS)


def small(px):
    """Five bars, each a whole number of pixels wide with whole-pixel gaps."""
    im = Image.new("RGBA", (px * SS, px * SS), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([0, 0, px * SS - 1, px * SS - 1], radius=px * SS * 0.22, fill=BG)
    bar = max(1, round(px / 10))       # 16 -> 2, 20 -> 2, 24 -> 2
    gap = max(1, round(px / 16))       # 16 -> 1, 20 -> 1, 24 -> 2
    width = 5 * bar + 4 * gap
    x0 = (px - width) // 2
    top = round(px * 0.17)
    tall = round(px * 0.56)
    base_y = round(px * 0.78)
    for i, f in enumerate([0.36, 0.68, 1.0, 0.68, 0.36]):
        x = x0 + i * (bar + gap)
        h = max(2, round(tall * f))
        d.rounded_rectangle([x * SS, top * SS, (x + bar) * SS - 1, (top + h) * SS - 1],
                            radius=bar * SS / 2, fill=BAR)
    d.rectangle([x0 * SS, base_y * SS, (x0 + width) * SS - 1, (base_y + max(1, px // 12)) * SS - 1], fill=BAR)
    return im.resize((px, px), Image.LANCZOS)


def icon(px):
    return small(px) if px <= 24 else full(px)


if __name__ == "__main__":
    for px in (16, 32, 48, 256):
        icon(px).save(f"assets/mdm-{px}.png")
    icon(128).save("extension/icon.png")
    sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    imgs = [icon(p) for p in sizes]
    imgs[-1].save("assets/mdm.ico", sizes=[(p, p) for p in sizes], append_images=imgs[:-1])
