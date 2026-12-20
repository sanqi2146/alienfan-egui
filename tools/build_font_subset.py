# -*- coding: utf-8 -*-
"""Build a tiny CJK font subset from all Chinese strings in the Rust sources.
Run from repo root: python tools/build_font_subset.py
Output: src/assets/font_cjk.ttf (~30KB) — embedded via include_bytes!.

When adding NEW Chinese text to the UI, re-run this script.
"""
import os
import re
import glob
import subprocess
import sys

SRC_PATTERNS = ["src/*.rs"]
OUT = "src/assets/font_cjk.ttf"
SOURCE_FONT = r"C:\Windows\Fonts\msyh.ttc"

# Collect every CJK char used in source (including comments — harmless).
chars = set()
for pat in SRC_PATTERNS:
    for path in glob.glob(pat):
        text = open(path, encoding="utf-8").read()
        chars.update(re.findall(r"[\u4e00-\u9fff]", text))

# Add full-width punctuation, ASCII, and common symbols used in UI.
extra = "　，。、：；（）！？％°·—－↺☾☀0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz %/:+-.()[]<>|"
chars.update(extra)

charlist = "".join(sorted(chars))
print(f"collected {len(charlist)} unique chars")

os.makedirs(os.path.dirname(OUT), exist_ok=True)

# pyftsubset from fonttools (installed)
cmd = [
    sys.executable, "-m", "fontTools.subset",
    SOURCE_FONT,
    "--font-number=0",  # msyh.ttc is a collection; index 0 = Microsoft YaHei
    f"--text={charlist}",
    "--output-file=" + OUT,
    "--flavor=",  # no woff, raw ttf for egui
    "--layout-features=*",
    "--no-hinting",
    "--desubroutinize",
]
result = subprocess.run(cmd, capture_output=True, text=True)
if result.returncode != 0:
    print("fonttools subset failed:", result.stderr[-1000:])
    sys.exit(1)

size = os.path.getsize(OUT)
print(f"wrote {OUT}: {size} bytes (was {os.path.getsize(SOURCE_FONT)} bytes)")
