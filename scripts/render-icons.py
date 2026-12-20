#!/usr/bin/env python3
"""Render the product icon set from the vector artwork (logo.svg).

The vector file is the single source of the artwork. This script turns it into
the committed raster files packaging needs:

* ``resources/icons/logo-1024.png``: master the macOS .icns is scaled from when
  no SVG renderer is installed on the build machine (see installer/unix/macos/icon.sh)
* ``resources/icons/hicolor/<N>x<N>/apps/proxyfiltergui.png``: the Linux icon
  theme sizes used by the .deb, .rpm and AppImage

The renderer is ``resvg`` (``cargo install resvg``) or ``rsvg-convert``. Nothing is
downloaded or installed by this script.

Usage: scripts/render-icons.py [--tool PATH]   regenerate the files
       scripts/render-icons.py --check         verify they exist with the right size
"""

import argparse
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RES = ROOT / "crates" / "proxyfilter" / "resources"
SVG = RES / "logo.svg"
MASTER = RES / "icons" / "logo-1024.png"
HICOLOR = RES / "icons" / "hicolor"
SIZES = (16, 24, 32, 48, 64, 128, 256, 512)
NAME = "proxyfiltergui.png"
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def targets():
    yield MASTER, 1024
    for size in SIZES:
        yield HICOLOR / f"{size}x{size}" / "apps" / NAME, size


def png_size(path):
    """Width and height from the IHDR chunk, without any imaging library."""
    head = path.read_bytes()[:24]
    if len(head) < 24 or head[:8] != PNG_MAGIC or head[12:16] != b"IHDR":
        raise ValueError(f"{path} is not a PNG")
    return struct.unpack(">II", head[16:24])


def check():
    problems = []
    for path, size in targets():
        if not path.is_file():
            problems.append(f"missing {path.relative_to(ROOT)}")
            continue
        try:
            found = png_size(path)
        except ValueError as error:
            problems.append(str(error))
            continue
        if found != (size, size):
            problems.append(f"{path.relative_to(ROOT)} is {found[0]}x{found[1]}, expected {size}x{size}")
    if not SVG.is_file():
        problems.append("missing logo.svg")
    return problems


def find_tool(explicit):
    if explicit:
        return Path(explicit)
    for name in ("resvg", "rsvg-convert"):
        found = shutil.which(name)
        if found:
            return Path(found)
    return None


def render(tool, size, out):
    out.parent.mkdir(parents=True, exist_ok=True)
    name = tool.stem.lower()
    if name == "resvg":
        command = [str(tool), "-w", str(size), "-h", str(size), str(SVG), str(out)]
    elif name == "rsvg-convert":
        command = [str(tool), "-w", str(size), "-h", str(size), str(SVG), "-o", str(out)]
    else:
        raise SystemExit(f"unsupported renderer: {tool.name} (use resvg or rsvg-convert)")
    subprocess.run(command, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("--tool", help="path to resvg or rsvg-convert")
    parser.add_argument("--check", action="store_true", help="only verify the committed files")
    args = parser.parse_args()
    if args.check:
        problems = check()
        for problem in problems:
            print(problem, file=sys.stderr)
        if problems:
            return 1
        print(f"Verified {len(list(targets()))} icon files against {SVG.name}")
        return 0
    tool = find_tool(args.tool)
    if tool is None:
        print("no SVG renderer found: install resvg (cargo install resvg) or librsvg, or pass --tool", file=sys.stderr)
        return 2
    # Render into a scratch folder first so a failed run never leaves a half-written set.
    with tempfile.TemporaryDirectory() as scratch:
        staged = []
        for path, size in targets():
            temp = Path(scratch) / f"{size}.png"
            render(tool, size, temp)
            staged.append((temp, path))
        for temp, path in staged:
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(temp, path)
    problems = check()
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
