import sys
from PIL import Image, ImageDraw
out = sys.argv[1]
S = 64 * 32  # supersampled canvas; the mark is drawn on a 64-unit grid
k = S / 64
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
P = lambda pts: [(x * k, y * k) for x, y in pts]
d.rounded_rectangle([0, 0, S - 1, S - 1], radius=14 * k, fill="#141416")
d.ellipse([41.5 * k, 21 * k, 46.5 * k, 26 * k], fill="#C9A45C")
d.polygon(P([(15, 40.5), (28, 22), (41, 40.5)]), fill="#3B6BF0")
d.polygon(P([(27, 40.5), (38.5, 28), (50, 40.5)]), fill="#3DB28B")
ink, w = "#F3EDE0", int(3 * k)
def line(a, b):
    d.line(P([a, b]), fill=ink, width=w)
    for x, y in (a, b):
        d.ellipse([(x - 1.5) * k, (y - 1.5) * k, (x + 1.5) * k, (y + 1.5) * k], fill=ink)
for a, b in [((12, 16), (52, 16)), ((52, 16), (52, 42)), ((52, 42), (12, 42)), ((12, 42), (12, 16)), ((24, 49), (40, 49)), ((32, 42), (32, 49))]:
    line(a, b)
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
big = img.resize((256, 256), Image.LANCZOS)
big.save(out + "/icon.ico", sizes=[(s, s) for s in sizes])
for name, s in [("32x32.png", 32), ("64x64.png", 64), ("128x128.png", 128), ("128x128@2x.png", 256), ("256x256.png", 256), ("512x512.png", 512), ("icon.png", 1024)]:
    img.resize((s, s), Image.LANCZOS).save(out + "/" + name)

img.resize((1024, 1024), Image.LANCZOS).save(out + "/icon.icns", sizes=[(16,16),(32,32),(64,64),(128,128),(256,256),(512,512),(1024,1024)])
