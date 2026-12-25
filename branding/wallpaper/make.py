"""Draw the tablet's wallpaper: soft ribbons of light in the accent colour on near-black, original artwork. Usage: make.py out.png [w h]"""
import sys, numpy as np
from PIL import Image
w, h = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (1920, 1920)
x, y = np.meshgrid(np.linspace(0, 1, w), np.linspace(0, 1, h)); rng = np.random.default_rng(7)
base = np.array([.030, .040, .042]); img = np.ones((h, w, 3)) * base
mint, teal, deep = np.array([.573, .812, .612]), np.array([.16, .52, .50]), np.array([.05, .20, .24])
glow = np.exp(-(((x-.95)/.75)**2 + ((y-1.02)/.55)**2)); img += glow[..., None]*deep*.75
for i in range(26):
    t = i/25; c = .92 - .46*t + .10*np.sin(2.1*x*np.pi*.8 + 1.1 + t*2.3) + .055*np.sin(5.2*x + t*4.4) - .30*(x-.35)*t
    d = y - c; width = .004 + .05*t**1.6
    edge = np.exp(-np.abs(d)/width)*(d < 0) + np.exp(-np.abs(d)/(width*.12))*(d >= 0)
    fade = np.clip((x-.02)*1.15, 0, 1)**1.25*(1-.72*t); col = mint*(1-t) + teal*t
    img += (edge*fade)[..., None]*col*.15
img = 1 - np.exp(-1.25*img); img += rng.normal(0, .0035, img.shape)
Image.fromarray((np.clip(img, 0, 1)*255 + .5).astype('uint8')).save(sys.argv[1], optimize=True)
