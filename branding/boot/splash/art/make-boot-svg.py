#!/usr/bin/env python3
"""Writes boot.svg, the picture of the boot screen split into named, movable parts, from the shapes and letters of the logo
(Hatch). To use other art, supply another boot.svg with the group names that src/scene.rs lists."""
import sys, pathlib
H = pathlib.Path(__file__).resolve().parent; sys.path.insert(0, str(H.parent.parent/'logo')); sys.dont_write_bytecode = True
import importlib; f = importlib.import_module('make-final'); m = f.m
st, dot, YOLK, INK, CREAM, MINT, EDGE = m.st, m.dot, m.YOLK, m.INK, m.CREAM, m.MINT, f.EDGE
# The two halves share one crack line, so that the egg can be closed. The cap is scaled a little when it is up, as in the logo.
Z = [(100, 316), (146, 350), (190, 310), (234, 354), (278, 310), (322, 354), (366, 310), (412, 316)]
line = 'L'.join(f'{x} {y}' for x, y in Z); back = 'L'.join(f'{x} {y}' for x, y in Z[::-1])
TOP, BOT = 'C100 190 172 70 256 70C340 70 412 190 412 316', 'C410 412 346 480 256 480C166 480 102 412 100 316Z'
P = {
 'shadow': dot(256, 494, 128, 13, '#151D1B'),
 'yolk': dot(256, 272, 144, 138, YOLK),
 'eye-l': dot(206, 238, 16, 22, INK)+dot(212, 229, 6, 7, CREAM), 'eye-r': dot(302, 238, 16, 22, INK)+dot(308, 229, 6, 7, CREAM),
 'lid-l': st('M188 236C194 250 218 250 224 236', 10, INK), 'lid-r': st('M284 236C290 250 314 250 320 236', 10, INK),
 'smile': st('M232 276C240 288 268 288 276 276', 10, INK),
 'mouth': f'<path d="M220 270C243 264 265 264 288 270C294 296 278 316 254 316C230 316 214 296 220 270Z" fill="{INK}"/>',
 'bowl': f.shell(f'M{line}{BOT}', CREAM, EDGE),
 'cap': f.shell(f'M100 316{TOP}L{back}Z', CREAM, EDGE),
 'whole': f.shell(f'M100 316{TOP}{BOT}', CREAM, EDGE)}
for i, (a, b) in enumerate(zip(Z, Z[1:])): P[f'crack-{i}'] = st(f'M{a[0]} {a[1]}L{b[0]} {b[1]}', 9, EDGE)
x = 0
for i, ch in enumerate('eyahOS'):
    d, adv = m.L[ch]; P[f'letter-{i}'] = f'<g transform="translate({x} 0)">{st(d, 54, MINT if ch in "OS" else CREAM)}</g>'; x += adv+90
print('width of the word', x-90)
(H/'boot.svg').write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="-40 -260 1200 780">\n<!-- made by make-boot-svg.py; the letters have their own origin -->\n'
  + ''.join(f'<g id="{k}">{v}</g>\n' for k, v in P.items()) + '</svg>\n')
