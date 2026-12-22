"""act.py OUT ACTION…: moves the mouse and types on the hidden display.

wait:S shot:NAME key:ctrl+s type:TEXT click:X,Y right:X,Y double:X,Y
move:X,Y drag:X,Y,X,Y wheel:N (N < 0 goes up) press release (the left button, held)
"""
import ctypes as C, os, subprocess, sys, time

X = C.CDLL("libX11.so.6")
T = C.CDLL("libXtst.so.6")
P, UL, UI, I = C.c_void_p, C.c_ulong, C.c_uint, C.c_int
X.XOpenDisplay.restype = P
X.XStringToKeysym.restype = UL
X.XDefaultRootWindow.restype = UL
X.XDefaultRootWindow.argtypes = [P]
X.XFlush.argtypes = [P]
X.XKeysymToKeycode.argtypes = [P, UL]
X.XKeycodeToKeysym.restype = UL
X.XKeycodeToKeysym.argtypes = [P, C.c_ubyte, I]
X.XQueryPointer.argtypes = [P, UL] + [P] * 7
X.XSetInputFocus.argtypes = [P, UL, I, UL]
T.XTestFakeKeyEvent.argtypes = [P, UI, I, UL]
T.XTestFakeMotionEvent.argtypes = [P, I, I, I, UL]
T.XTestFakeButtonEvent.argtypes = [P, UI, I, UL]
d = X.XOpenDisplay(os.environ["DISPLAY"].encode())
NAMES = {"ctrl": "Control_L", "shift": "Shift_L", "alt": "Alt_L", "enter": "Return", "esc": "Escape", "tab": "Tab",
         "space": "space", "up": "Up", "down": "Down", "left": "Left", "right": "Right", "back": "BackSpace",
         "del": "Delete", "home": "Home", "end": "End"}


def press(code, on):
    T.XTestFakeKeyEvent(d, code, on, 0)
    X.XFlush(d)
    time.sleep(0.012)


def code_of(name):
    return X.XKeysymToKeycode(d, X.XStringToKeysym(NAMES.get(name, name).encode()))


def key(s):
    codes = [code_of(n) for n in s.split("+")]
    for c in codes:
        press(c, 1)
    # Alone, a key that is up again within one frame was never down.
    time.sleep(0.05 if len(codes) == 1 else 0)
    for c in codes[::-1]:
        press(c, 0)
    time.sleep(0.08)


def write(s):
    for ch in s:
        sym = 0xFF0D if ch == "\n" else ord(ch)
        code = X.XKeysymToKeycode(d, sym)
        shift = X.XKeycodeToKeysym(d, code, 0) != sym
        if shift:
            press(code_of("shift"), 1)
        press(code, 1)
        press(code, 0)
        if shift:
            press(code_of("shift"), 0)
        time.sleep(0.02)


def move(x, y):
    T.XTestFakeMotionEvent(d, -1, x, y, 0)
    X.XFlush(d)
    time.sleep(0.12)


def button(n, on):
    T.XTestFakeButtonEvent(d, n, on, 0)
    X.XFlush(d)
    time.sleep(0.04)


def click(x, y, n=1, times=1):
    move(x, y)
    for _ in range(times):
        button(n, 1)
        button(n, 0)
    time.sleep(0.3)


def focus():
    r, w, i, m = UL(), UL(), [I() for _ in range(4)], UI()
    X.XQueryPointer(d, X.XDefaultRootWindow(d), C.byref(r), C.byref(w), *[C.byref(v) for v in i], C.byref(m))
    if w.value:
        X.XSetInputFocus(d, w.value, 1, 0)
        X.XFlush(d)


def shot(name):
    # NOCURSOR=1: ffmpeg draws the pointer into the picture unless told not to.
    mouse = ["-draw_mouse", "0"] if os.environ.get("NOCURSOR") else []
    subprocess.run([os.environ.get("FFMPEG") or "ffmpeg", "-loglevel", "error", "-y", "-f", "x11grab", *mouse,
                    "-video_size", os.environ.get("SIZE", "1440x900"), "-i", os.environ["DISPLAY"], "-frames:v", "1",
                    name])


out = sys.argv[1]
focused = False
for a in sys.argv[2:]:
    op, _, v = a.partition(":")
    at = [int(n) for n in v.split(",")] if op in ("click", "right", "double", "move", "drag", "wheel") else []
    if op != "wait" and not focused:
        focus()
        focused = True
    if op == "wait":
        time.sleep(float(v))
    elif op == "shot":
        shot(f"{out}-{v}.png")
    elif op == "key":
        key(v)
    elif op == "type":
        write(v.replace("\\n", "\n"))
    elif op == "click":
        click(*at)
    elif op == "right":
        click(*at, n=3)
    elif op == "double":
        click(*at, times=2)
    elif op == "move":
        move(*at)
    elif op == "press":
        button(1, 1)
    elif op == "release":
        button(1, 0)
    elif op == "drag":
        # As a hand drags: the program sees the press, then the moves, frame by frame.
        move(*at[:2])
        time.sleep(0.1)
        button(1, 1)
        time.sleep(0.1)
        for i in range(1, 25):
            move(at[0] + (at[2] - at[0]) * i // 24, at[1] + (at[3] - at[1]) * i // 24)
            time.sleep(0.04)
        time.sleep(0.1)
        button(1, 0)
    elif op == "wheel":
        for _ in range(abs(at[0])):
            button(5 if at[0] > 0 else 4, 1)
            button(5 if at[0] > 0 else 4, 0)
        time.sleep(0.3)
