import json
import pathlib
import subprocess
import sys

w, h = 1280, 720
failures = []
for ext in ("h264", "hevc"):
    stream = pathlib.Path(sys.argv[1]) / ("patches." + ext)
    try:
        meta = json.loads(subprocess.check_output(
            ["ffprobe", "-v", "error", "-f", ext, "-select_streams", "v:0", "-show_streams", "-of", "json", str(stream)]
        ))["streams"][0]
        names = ("codec_name", "width", "height", "color_range", "color_space", "color_primaries", "color_transfer")
        actual_meta = [meta.get(name) for name in names]
        wanted_meta = [ext, w, h, "tv", "bt709", "bt709", "iec61966-2-1"]
        print(f"{ext} bitstream tags: {dict(zip(names, actual_meta))}", flush=True)
        if actual_meta != wanted_meta:
            failures.append(f"{ext}: bitstream metadata does not match the requested attributes")
        bits = subprocess.check_output(
            ["ffmpeg", "-v", "error", "-f", ext, "-i", str(stream), "-frames:v", "1",
             "-pix_fmt", "yuv420p", "-f", "rawvideo", "pipe:1"]
        )
        if len(bits) != w*h*3//2:
            raise ValueError(f"{ext}: no complete decoded YUV frame")
        for center_x, expected in ((320, (173, 42, 26)), (960, (63, 102, 240))):
            def patch(start, stride, x, y):
                return sum(bits[start + yy*stride + xx] for yy in range(y-8, y+8)
                           for xx in range(x-8, x+8)) / 256
            values = (
                patch(0, w, center_x, 360),
                patch(w*h, w//2, center_x//2, 180),
                patch(w*h + w*h//4, w//2, center_x//2, 180),
            )
            print(f"{ext} decoded patch {center_x}: {values}", flush=True)
            if any(abs(a-b) > 10 for a,b in zip(values, expected)):
                failures.append(f"{ext}: decoded patch {center_x} out of tolerance")
    except (subprocess.CalledProcessError, ValueError, IndexError, KeyError) as err:
        failures.append(f"{ext}: {err}")
if failures:
    raise SystemExit("\n".join(failures))
