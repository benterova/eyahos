# A long page like a news feed: text, gradients, shadows, pictures made on the spot. No network.
import random
random.seed(1); w = "tablet screen quick river stone light music window paper garden north signal copper maple harbor".split()
print("<!doctype html><title>fgstat</title><meta name=viewport content='width=device-width'><style>body{margin:0;font:17px sans-serif;background:#f4f4f6}article{margin:16px auto;max-width:900px;background:#fff;border-radius:14px;box-shadow:0 2px 14px #0003;padding:20px}canvas{width:100%;height:260px;border-radius:10px}h2{margin:.2em 0}header{position:sticky;top:0;background:#fffc;backdrop-filter:blur(8px);padding:14px;z-index:2}.r{display:flex;gap:8px}.r i{flex:1;height:60px;border-radius:8px}</style><header>Test page</header>")
for n in range(250):
    c = random.randrange(360)
    print(f"<article><h2>{' '.join(random.choices(w,k=6)).title()}</h2><canvas width=900 height=260 data-c={c}></canvas><p>{' '.join(random.choices(w,k=110))}.</p><div class=r>" + ''.join(f"<i style='background:linear-gradient({k*40}deg,hsl({c+k*30},70%,60%),hsl({c+k*50},70%,40%))'></i>" for k in range(6)) + "</div></article>")
print("<script>const o=new IntersectionObserver((l,o)=>l.forEach(e=>{if(!e.isIntersecting)return;let c=e.target,x=c.getContext('2d');for(let i=0;i<300;i++){x.fillStyle=`hsl(${+c.dataset.c+i},70%,${30+i%50}%)`;x.fillRect(Math.random()*900,Math.random()*260,40,40)}o.unobserve(c)}),{rootMargin:'300px'});document.querySelectorAll('canvas').forEach(c=>o.observe(c))</script>")
