"""Makes the logo's smaller versions from assets/logo/manchego.webp, the original.

    python tools/make_logos.py

Writes assets/logo/manchego-<width>.webp for each width in WIDTHS: the report embeds the 64 px one
(its header logo and tab icon), the examples page the 64 px one (tab icon) and the 128 px one, the
README shows the 256 px one.
Run it again after changing the original. Needs Pillow."""
import os
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DIR = os.path.join(ROOT, 'assets', 'logo')
WIDTHS = (64, 128, 256)


def main():
    src = Image.open(os.path.join(DIR, 'manchego.webp')).convert('RGBA')
    # resize with premultiplied alpha, so the cutout's edges don't pick up the transparent pixels' colour
    pre = src.convert('RGBa')
    for w in WIDTHS:
        h = round(src.height * w / src.width)
        img = pre.resize((w, h), Image.LANCZOS).convert('RGBA')
        path = os.path.join(DIR, f'manchego-{w}.webp')
        img.save(path, 'WEBP', quality=90, alpha_quality=100, method=6)
        print(f'{os.path.relpath(path, ROOT)}: {w} x {h}, {os.path.getsize(path)} bytes')


if __name__ == '__main__':
    main()
