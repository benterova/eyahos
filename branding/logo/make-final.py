#!/usr/bin/env python3
"""Writes the final eyahOS logo (concept B, Hatch) into final/: icons, one-colour icon, lockups, PNG sizes, and a check sheet
in final/check.png. Own shapes and lettering. Usage: make-final.py  (needs rsvg-convert and Pillow)"""
import sys, pathlib
sys.dont_write_bytecode = True
import importlib; m = importlib.import_module('make-concepts')
from PIL import Image, ImageDraw
H = pathlib.Path(__file__).resolve().parent/'final'; H.mkdir(exist_ok=True)
CREAM, YOLK, INK, MINT, DEEP, dot = m.CREAM, m.YOLK, m.INK, m.MINT, m.DEEP, m.dot
EDGE = '#BFA976'      # thin line around the cream shell: needed on white, quiet on black
BOWL = 'M100 316L146 350L190 310L234 354L278 310L322 354L366 310L412 316C410 412 346 480 256 480C166 480 102 412 100 316Z'
CAP = 'M124 168C138 88 192 36 256 36C320 36 374 88 388 168L344 194L300 160L256 196L212 160L168 194Z'
def shell(d, s, e, w=8): # line underneath, shell on top, both with round corners
    return f'<path d="{d}" fill="{e}" stroke="{e}" stroke-width="{16+2*w}" stroke-linejoin="round"/><path d="{d}" fill="{s}" stroke="{s}" stroke-width="16" stroke-linejoin="round"/>'
def full(s=CREAM, e=EDGE):
    return ''.join([dot(256, 272, 144, 138, YOLK), shell(BOWL, s, e), f'<g transform="rotate(12 256 150)">{shell(CAP, s, e)}</g>',
        dot(206, 252, 16, 22, INK), dot(302, 252, 16, 22, INK), dot(212, 243, 6, 7, CREAM), dot(308, 243, 6, 7, CREAM),
        f'<path d="M220 286C243 280 265 280 288 286C294 312 278 332 254 332C230 332 214 312 220 286Z" fill="{INK}"/>'])
# Small sizes: two teeth instead of four, eyes twice as large and close together, no highlights, fills the square.
SBOWL = 'M80 344L168 392L256 338L344 392L432 344C430 440 360 496 256 496C152 496 82 440 80 344Z'
SCAP = 'M110 140C124 60 184 16 256 16C328 16 388 60 402 140L328 112L256 146L184 112Z'
def small(s=CREAM, e=EDGE, w=8):
    sh = lambda d: f'<path d="{d}" fill="{s}" stroke="{e}" stroke-width="{2*w}" stroke-linejoin="round"/>'
    return ''.join([dot(256, 262, 158, 158, YOLK), sh(SBOWL), f'<g transform="rotate(12 256 150)">{sh(SCAP)}</g>',
        dot(200, 234, 27, 36, INK), dot(312, 234, 27, 36, INK), f'<path d="M212 290H300C300 326 282 344 256 344C230 344 212 326 212 290Z" fill="{INK}"/>'])
# One colour, 16 units: the two halves of the shell, and only eyes and mouth between them.
SYM = ('<path transform="rotate(12 8 5)" d="M3.1 5C3.4 2 5.4 .4 8 .4S12.6 2 12.9 5L10.5 4L8 5.3L5.5 4Z"/>'
       '<ellipse cx="6.1" cy="7.9" rx=".95" ry="1.2"/><ellipse cx="9.9" cy="7.9" rx=".95" ry="1.2"/>'
       '<path d="M2.2 9.6L5.1 11.6L8 10.1L10.9 11.6L13.8 9.6C13.9 13.4 11.6 15.6 8 15.6S2.1 13.4 2.2 9.6Z"/>')
def out(n, s): (H/n).write_text(s); return s
def sq(b, v='0 0 512 512', px=512): return f'<svg xmlns="http://www.w3.org/2000/svg" width="{px}" height="{px}" viewBox="{v}">{b}</svg>\n'
def lock(dark):
    c1, c2 = (CREAM, MINT) if dark else (INK, DEEP); w, n = m.word('eyahOS', 54, c1, c2, 90)
    return f'<svg xmlns="http://www.w3.org/2000/svg" width="{530+int(n)}" height="512" viewBox="0 0 {530+int(n)} 512">{full()}<g transform="translate(478 362)">{w}</g></svg>\n'
if __name__ == '__main__':
    big, sml = out('eyahos.svg', sq(full(), '8 8 496 496')), out('eyahos-small.svg', sq(small(), px=24))
    sym = out('eyahos-symbolic.svg', sq(f'<g fill="#232323">{SYM}</g>', '0 0 16 16', 16))
    ld, ll = out('eyahos-logo-dark.svg', lock(True)), out('eyahos-logo-light.svg', lock(False))
    for s in (16, 24, 32, 48, 64, 128, 256, 512): m.png(sml if s < 32 else big, s).save(H/f'eyahos-{s}.png', optimize=True)
    mint = sq(full(MINT, MINT), '8 8 496 496')
    S = Image.new('RGB', (1900, 1180)); d = ImageDraw.Draw(S)
    for k, bg in enumerate(((9, 12, 13), (246, 248, 244))):
        y = k*590; d.rectangle((0, y, 1900, y+590), fill=bg)
        def put(im, x, yy): S.paste(im, (x, y+yy), im)
        put(m.png(big, 512), 20, 40); put(m.png((ld, ll)[k], w=760), 560, 20); put(m.png(mint, 200), 1340, 40)
        x = 1560
        for s in (64, 48, 32, 24, 16): put(Image.open(H/f'eyahos-{s}.png'), x, 60); x += s+14
        x = 1560; c = (255, 255, 255) if not k else (40, 40, 40)
        for s in (48, 32, 24, 16):
            a = m.png(sym, s).getchannel('A'); q = Image.new('RGBA', a.size, c+(0,)); q.putalpha(a); put(q, x, 160); x += s+14
        x = 560
        for im in (Image.open(H/'eyahos-24.png'), Image.open(H/'eyahos-16.png'), m.png(big, 16)): put(im.resize((240, 240), 0), x, 320); x += 260
        for s in (24, 16):
            a = m.png(sym, s).getchannel('A').resize((240, 240), 0); q = Image.new('RGBA', a.size, c+(0,)); q.putalpha(a); put(q, x, 320); x += 260
    S.save(H/'check.png', optimize=True)
