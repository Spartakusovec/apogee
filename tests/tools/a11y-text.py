#!/usr/bin/python3 -I
"""Prints the text Apogee's windows show (labels, buttons…), one item per line, read through
the accessibility interface (AT-SPI) – what a screen reader would read. Used by tests/smoke.sh
to check what popups and Settings pages show, not only that they open.
    a11y-text.py [window title or role filter]"""
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402


def walk(node, out, depth=0):
    if node is None or depth > 60:
        return
    try:
        name = node.get_name() or ""
        if name.strip():
            out.append(name.strip())
        for i in range(node.get_child_count()):
            walk(node.get_child_at_index(i), out, depth + 1)
    except Exception:  # a widget can disappear while it's read
        pass


desktop = Atspi.get_desktop(0)
out = []
for i in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(i)
    if app is not None and "apogee" in (app.get_name() or "").lower():
        walk(app, out)
print("\n".join(out))
