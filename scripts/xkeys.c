// Test helper: sends real X key events via XTEST. usage: xkeys ARG...
// Also `wheel:N[,X,Y]` (N clicks, negative = up, at (X,Y) default (300,300)) and `resize:W,H` (resizes the app's top-level window; no WM needed).
// Mouse: `mv:X,Y` moves the pointer, `bd:N`/`bu:N` press/release button N (1 left, 2 middle, 3 right); a `shift+` prefix holds Shift.
// ARG is `t:TEXT` (typed literally) or `[ctrl+|shift+|alt+]KEYSYM` (e.g. Return, F6, ctrl+s).
#include <X11/Xlib.h>
#include <X11/XKBlib.h>
#include <X11/keysym.h>
#include <X11/extensions/XTest.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void press(Display* d, KeySym ks, unsigned mods) {
  KeyCode kc = XKeysymToKeycode(d, ks);
  KeyCode mk[3] = {XKeysymToKeycode(d, XK_Control_L), XKeysymToKeycode(d, XK_Shift_L), XKeysymToKeycode(d, XK_Alt_L)};
  for (int i = 0; i < 3; i++) if (mods >> i & 1) XTestFakeKeyEvent(d, mk[i], True, 0);
  XTestFakeKeyEvent(d, kc, True, 0);
  XTestFakeKeyEvent(d, kc, False, 0);
  for (int i = 2; i >= 0; i--) if (mods >> i & 1) XTestFakeKeyEvent(d, mk[i], False, 0);
  XFlush(d);
  usleep(30000);
}

int main(int argc, char** argv) {
  Display* d = XOpenDisplay(NULL);
  if (!d) return 1;
  for (int i = 1; i < argc; i++) {
    char* a = argv[i];
    unsigned mods = 0;
    for (;;) {
      if (!strncmp(a, "ctrl+", 5)) mods |= 1, a += 5;
      else if (!strncmp(a, "shift+", 6)) mods |= 2, a += 6;
      else if (!strncmp(a, "alt+", 4)) mods |= 4, a += 4;
      else break;
    }
    if (!strncmp(a, "mv:", 3)) {
      int x, y;
      sscanf(a + 3, "%d,%d", &x, &y);
      XTestFakeMotionEvent(d, 0, x, y, 0);
      XFlush(d);
      usleep(30000);
    } else if (!strncmp(a, "bd:", 3) || !strncmp(a, "bu:", 3)) {
      KeyCode sh = XKeysymToKeycode(d, XK_Shift_L);
      if (mods & 2) XTestFakeKeyEvent(d, sh, True, 0);
      XTestFakeButtonEvent(d, atoi(a + 3), a[1] == 'd', 0);
      if (mods & 2) XTestFakeKeyEvent(d, sh, False, 0);
      XFlush(d);
      usleep(30000);
    } else if (!strncmp(a, "wheel:", 6)) {
      int n, x = 300, y = 300;
      sscanf(a + 6, "%d,%d,%d", &n, &x, &y);
      int b = n < 0 ? 4 : 5;
      XTestFakeMotionEvent(d, 0, x, y, 0);
      for (int k = abs(n); k--;) { XTestFakeButtonEvent(d, b, True, 0); XTestFakeButtonEvent(d, b, False, 0); }
      XFlush(d);
      usleep(30000);
    } else if (!strncmp(a, "resize:", 7)) {
      unsigned w, h, nc;
      Window r, p, *c;
      sscanf(a + 7, "%u,%u", &w, &h);
      XQueryTree(d, DefaultRootWindow(d), &r, &p, &c, &nc);
      if (nc) XResizeWindow(d, c[nc - 1], w, h);
      XFlush(d);
    } else if (!strncmp(a, "t:", 2)) {  // Literal text: shift when the keycode needs it.
      for (a += 2; *a; a++) {
        KeySym ks = (unsigned char)*a;  // Latin-1 keysyms equal their codepoints.
        KeyCode kc = XKeysymToKeycode(d, ks);
        unsigned sh = XkbKeycodeToKeysym(d, kc, 0, 0) != ks ? 2 : 0;
        press(d, ks, mods | sh);
      }
    } else {
      KeySym ks = XStringToKeysym(a);
      if (ks == NoSymbol) { fprintf(stderr, "bad key %s\n", a); return 1; }
      press(d, ks, mods);
    }
  }
  XCloseDisplay(d);
  return 0;
}
