"""Inspect a Linux executable without invoking it. Optionally enforce the target glibc floor."""

from pathlib import Path
import argparse
import os
import platform
import re
import subprocess
import sys


def version(text):
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+){1,2}", text):
        raise ValueError(f"Invalid glibc version {text!r}")
    return tuple(int(part) for part in text.split("."))


def minimum(output):
    versions = re.findall(r"\bGLIBC_([0-9]+(?:\.[0-9]+){1,2})\b", output)
    if not versions:
        raise ValueError("Cannot determine the glibc requirement")
    return max(versions, key=version)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--maximum", default=os.getenv("PF_MAX_GLIBC"))
    parser.add_argument("--arch", choices=("x86_64", "aarch64"), default=platform.machine())
    args = parser.parse_args()
    path = args.binary.resolve(strict=True)
    with path.open("rb") as binary:
        header = binary.read(20)
    if len(header) < 20 or header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[16:18], "little") not in (2, 3):
        raise ValueError("Expected a little-endian 64-bit Linux executable")
    if int.from_bytes(header[18:20], "little") != {"x86_64": 62, "aarch64": 183}.get(args.arch):
        raise ValueError("Unexpected Linux executable architecture")
    output = subprocess.check_output(
        ["readelf", "--program-headers", "--version-info", "--wide", str(path)],
        env={**os.environ, "LC_ALL": "C"}, text=True, timeout=30,
    )
    # PIE executables and shared libraries both use ET_DYN. This desktop build
    # requires the architecture's glibc loader and a version needs section.
    loader = {"x86_64": "ld-linux-x86-64.so.2", "aarch64": "ld-linux-aarch64.so.1"}[args.arch]
    if not re.search(r"Requesting program interpreter: [^\n]*/" + re.escape(loader) + r"\]", output):
        raise ValueError("Expected a dynamically linked glibc application")
    required = minimum(output.partition("Version needs section")[2])
    print(f"Linux {args.arch} requires glibc {required} or later")
    if args.maximum and version(required) > version(args.maximum):
        raise ValueError(f"Requires glibc {required} but the target supports {args.maximum}. Rebuild on the target baseline.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, subprocess.SubprocessError) as failure:
        print(f"ELF verification failed: {failure}", file=sys.stderr)
        sys.exit(1)
