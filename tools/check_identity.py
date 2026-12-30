#!/usr/bin/env python3
"""Verify that active NearMount sources contain no legacy identity."""
from __future__ import annotations
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCAN_DIRS = ["rust", "tools", "installer", ".github", "docs"]
SCAN_FILES = ["README.md"]
if (ROOT / "android/android/app/src").is_dir():
    SCAN_DIRS.append("android/android/app/src")
    SCAN_FILES.append("android/android/app/build.gradle")
SKIP_DIR_NAMES = {"target", ".gradle", "build", ".git", "__pycache__", "jniLibs"}
SKIP_SUFFIXES = {".exe", ".dll", ".so", ".apk", ".msi", ".png", ".ico", ".jpg", ".jpeg", ".webp", ".bin", ".jar", ".class", ".dex", ".lock"}
FORBIDDEN = re.compile(r"device[._-]*connect|pair[._-]*disk|relay[._-]*disk|disk[._-]*wx|disk[._-]*hatch", re.IGNORECASE)

def files():
    for name in SCAN_FILES:
        p = ROOT / name
        if p.is_file(): yield p
    for d in SCAN_DIRS:
        b = ROOT / d
        if not b.is_dir(): continue
        for p in sorted(b.rglob("*")):
            if p.is_file() and not any(x in SKIP_DIR_NAMES for x in p.parts) and p.suffix.lower() not in SKIP_SUFFIXES:
                yield p

def main():
    errors = []
    for p in files():
        rel = p.relative_to(ROOT).as_posix()
        text = p.read_text(encoding="utf-8", errors="replace")
        for n, line in enumerate(text.splitlines(), 1):
            if FORBIDDEN.search(line): errors.append(f"{rel}:{n}: legacy identity")
    bg = ROOT / "android/android/app/build.gradle"
    if bg.is_file():
        t = bg.read_text(encoding="utf-8")
        if "com.nearmount" not in t: errors.append("build.gradle: package identity")
    ins = ROOT / "installer/nearmount.iss"
    if ins.is_file():
        t = ins.read_text(encoding="utf-8")
        if "MyAppExeName" not in t: errors.append("installer: app executable missing")
    if errors:
        print("\n".join(errors)); return 1
    print("Identity check passed")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
