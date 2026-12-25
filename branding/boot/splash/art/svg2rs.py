#!/usr/bin/env python3
"""Turns boot.svg into src/shapes.rs: flattened outlines with a colour, grouped by the id of the top-level groups.
Reads the small part of SVG that the art uses: path (M L H V C Q Z, absolute), circle, ellipse, fill, round strokes, translate."""
import re, math, pathlib, xml.etree.ElementTree as ET
H = pathlib.Path(__file__).resolve().parent; TOL = .12
def curve(p, q, r, s):
    n = max(2, math.ceil(math.sqrt(max(math.dist(p, q), math.dist(q, r), math.dist(r, s))/TOL)*.55)); out = []
    for i in range(1, n+1):
        t = i/n; u = 1-t; out.append(tuple(u**3*a+3*u*u*t*b+3*u*t*t*c+t**3*d for a, b, c, d in zip(p, q, r, s)))
    return out
def flatten(d):
    tok = re.findall(r'[A-Za-z]|-?\d*\.?\d+', d); i = 0; subs = []; cur = None; cmd = None
    def num():
        nonlocal i; i += 1; return float(tok[i-1])
    while i < len(tok):
        if tok[i].isalpha(): cmd = tok[i]; i += 1
        if cmd == 'M': cur = (num(), num()); subs.append([cur]); cmd = 'L'
        elif cmd == 'L': cur = (num(), num()); subs[-1].append(cur)
        elif cmd == 'H': cur = (num(), cur[1]); subs[-1].append(cur)
        elif cmd == 'V': cur = (cur[0], num()); subs[-1].append(cur)
        elif cmd == 'C':
            b, c, e = (num(), num()), (num(), num()), (num(), num()); subs[-1] += curve(cur, b, c, e); cur = e
        elif cmd == 'Q':
            b, e = (num(), num()), (num(), num())
            subs[-1] += curve(cur, tuple(a+2/3*(k-a) for a, k in zip(cur, b)), tuple(a+2/3*(k-a) for a, k in zip(e, b)), e); cur = e
        elif cmd == 'Z': subs[-1].append(subs[-1][0]); cur = subs[-1][0]; cmd = None
        else: raise SystemExit(f'path command {cmd} is not supported')
    return subs
def ccw(p): return p if sum(a[0]*b[1]-b[0]*a[1] for a, b in zip(p, p[1:]+p[:1])) > 0 else p[::-1]
def ell(x, y, rx, ry):
    n = max(12, math.ceil(math.pi/math.acos(1-min(.5, TOL/max(rx, ry))))); return [(x+rx*math.cos(2*math.pi*k/n), y+ry*math.sin(2*math.pi*k/n)) for k in range(n)]
def stroke(line, w):
    """Quads along the line, full circles at the ends, wedges on the outside of the bends. Overlaps are fine: the filler counts windings."""
    r = w/2; pts = [line[0]]+[b for a, b in zip(line, line[1:]) if math.dist(a, b) > 1e-6]; closed = math.dist(pts[0], pts[-1]) < 1e-6 and len(pts) > 2
    out = []
    for a, b in zip(pts, pts[1:]):
        L = math.dist(a, b); nx, ny = -(b[1]-a[1])/L*r, (b[0]-a[0])/L*r
        out.append(ccw([(a[0]+nx, a[1]+ny), (b[0]+nx, b[1]+ny), (b[0]-nx, b[1]-ny), (a[0]-nx, a[1]-ny)]))
    for p in ([] if closed else [pts[0], pts[-1]]): out.append(ccw(ell(*p, r, r)))
    for k in list(range(1, len(pts)-1))+([0] if closed else []):
        a, b, c = (pts[-2] if k == 0 else pts[k-1]), pts[k], pts[k+1]
        t1, t2 = math.atan2(b[1]-a[1], b[0]-a[0]), math.atan2(c[1]-b[1], c[0]-b[0]); d = (t2-t1+math.pi) % (2*math.pi)-math.pi
        if abs(d) < 1e-3: continue
        s = -1 if d > 0 else 1; n = max(1, math.ceil(abs(d)/.25))
        out.append(ccw([b]+[(b[0]+s*r*math.cos(t1+math.pi/2+d*j/n), b[1]+s*r*math.sin(t1+math.pi/2+d*j/n)) for j in range(n+1)]))
    return out
def walk(e, dx, dy, out):
    m = re.fullmatch(r'translate\(\s*(-?[\d.]+)[ ,]+(-?[\d.]+)\s*\)', e.get('transform', 'translate(0 0)'))
    if not m: raise SystemExit('only translate() is supported')
    dx += float(m[1]); dy += float(m[2]); tag = e.tag.split('}')[-1]; g = lambda k: float(e.get(k)); polys = []
    if tag == 'path':
        subs = flatten(e.get('d')); fill, line = e.get('fill'), e.get('stroke')
        body = [ccw(s) for s in subs] if fill != 'none' else []; edge = [c for s in subs for c in stroke(s, g('stroke-width'))] if line else []
        if fill == line: polys = [(fill, body+edge)]        # one colour: one shape, so that no seam shows
        else: polys = [(c, o) for c, o in ((fill, body), (line, edge)) if o]
    elif tag in ('ellipse', 'circle'):
        rx, ry = (g('r'), g('r')) if tag == 'circle' else (g('rx'), g('ry')); polys = [(e.get('fill'), [ell(g('cx'), g('cy'), rx, ry)])]
    for c, cs in polys: out.append((int(c[1:], 16), [[(x+dx, y+dy) for x, y in p] for p in cs]))
    for k in e: walk(k, dx, dy, out)
parts = []
for g in ET.parse(H/'boot.svg').getroot():
    out = []; walk(g, 0, 0, out); parts.append((g.get('id'), out))
o = ['// Made by art/svg2rs.py from art/boot.svg. Do not edit.', 'use crate::raster::{Part, Shape};', 'pub static PARTS: &[Part] = &[']
for n, shapes in parts:
    o.append(f'    Part {{ name: "{n}", shapes: &[')
    for c, cs in shapes:
        o.append(f'        Shape {{ color: 0x{c:06X}, outlines: &[')
        o += ['            &['+', '.join(f'({x:.2f}, {y:.2f})' for x, y in p)+'],' for p in cs]; o.append('        ] },')
    o.append('    ] },')
o.append('];\n'); (H.parent/'src/shapes.rs').write_text('\n'.join(o)); print(len(parts), 'parts,', sum(len(p) for _, s in parts for _, c in s for p in c), 'points')
