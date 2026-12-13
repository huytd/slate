#!/usr/bin/env python3
"""Key-to-pixels latency: how long after a key press the editor shows it.

    keylatency.py WINDOW_ID [--keys 15] [--gap 0.5] [--display :99]

Sends single key presses with XTest into the focused editor and polls the
window image until the caret's line changes. The first press calibrates
which screen band holds the caret line (from a full-window diff), and later
presses poll only that band, so a sample costs a couple of milliseconds.
Prints one number per press (ms), then "median <ms>". Needs python-xlib (the
dev venv from setup-linux.sh has it). The editor caret does not blink, so
any change in the band comes from the key press.
"""
import argparse
import statistics
import sys
import time

import Xlib.display
import Xlib.X
import Xlib.XK
from Xlib.ext import xtest


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("window", type=lambda s: int(s, 0))
    ap.add_argument("--keys", type=int, default=15)
    ap.add_argument("--gap", type=float, default=0.5, help="idle seconds between presses")
    ap.add_argument("--timeout", type=float, default=5.0)
    ap.add_argument("--display", default=None)
    a = ap.parse_args()

    d = Xlib.display.Display(a.display)
    win = d.create_resource_object("window", a.window)
    g = win.get_geometry()
    w, h = g.width, g.height
    # Read pixels from the root window: reading the app window's own drawable
    # does not see frames presented through the Vulkan swapchain.
    root = d.screen().root
    ox, oy = win.translate_coords(root, 0, 0).x, win.translate_coords(root, 0, 0).y
    ox, oy = -ox, -oy
    keycode = d.keysym_to_keycode(Xlib.XK.string_to_keysym("x"))

    def press():
        xtest.fake_input(d, Xlib.X.KeyPress, keycode)
        xtest.fake_input(d, Xlib.X.KeyRelease, keycode)
        d.sync()

    def grab(x, y, gw, gh):
        return root.get_image(ox + x, oy + y, gw, gh, Xlib.X.ZPixmap, 0xFFFFFFFF).data

    # Calibrate: which rows of the text area (left 70% of the window, so not the
    # navigator, status bar or minimap) change when a key is typed?
    tw = int(w * 0.7)
    before = grab(0, 0, tw, h)
    press()
    time.sleep(2.0)
    after = grab(0, 0, tw, h)
    stride = tw * 4

    def changed_px(y):
        r0, r1 = before[y * stride:(y + 1) * stride], after[y * stride:(y + 1) * stride]
        return 0 if r0 == r1 else sum(r0[i:i + 4] != r1[i:i + 4] for i in range(0, stride, 4))

    # Group changed rows into clusters (the caret line, the tab's dirty dot,
    # ...) and poll the cluster with the most changed pixels: the typed text.
    clusters = []
    for y in range(h):
        n = changed_px(y)
        if not n:
            continue
        if clusters and y - clusters[-1][1] <= 3:
            clusters[-1][1] = y
            clusters[-1][2] += n
        else:
            clusters.append([y, y, n])
    if not clusters:
        print("calibration failed: typing changed nothing in the text area", file=sys.stderr)
        sys.exit(1)
    c = max(clusters, key=lambda c: c[2])
    y0, y1 = max(0, c[0] - 2), min(h, c[1] + 3)
    band = (0, y0, tw, y1 - y0)

    samples = []
    for _ in range(a.keys):
        time.sleep(a.gap)
        ref = grab(*band)
        t0 = time.perf_counter()
        press()
        while True:
            if grab(*band) != ref:
                samples.append((time.perf_counter() - t0) * 1000)
                break
            if time.perf_counter() - t0 > a.timeout:
                samples.append(a.timeout * 1000)
                break
        print(f"{samples[-1]:.1f}")
    print(f"median {statistics.median(samples):.2f}")


if __name__ == "__main__":
    main()
