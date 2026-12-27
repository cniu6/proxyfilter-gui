#!/usr/bin/env python3
"""Fail unless each Windows program carries an icon every Windows can draw.

Explorer, shortcuts and download lists show a blank page when the icon is
missing or a size below 256 pixels is stored as PNG.

usage: check-windows-icon.py <program.exe>...
"""
import struct
import sys

RT_ICON, RT_GROUP_ICON = 3, 14


def resources(data):
    """{type: {name: bytes}} of the icon resources in a PE file."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count, optional = struct.unpack_from("<H12xH", data, pe + 6)
    magic = struct.unpack_from("<H", data, pe + 24)[0]
    directories = pe + 24 + (96 if magic == 0x10B else 112)
    root_rva = struct.unpack_from("<I", data, directories + 16)[0]
    if not root_rva:
        return {}
    sections = [
        struct.unpack_from("<IIII", data, pe + 24 + optional + 40 * i + 8)
        for i in range(count)
    ]

    def offset(rva):
        for virtual_size, address, raw_size, raw in sections:
            if address <= rva < address + max(virtual_size, raw_size):
                return raw + rva - address
        raise ValueError(f"address {rva:#x} is in no section")

    root = offset(root_rva)

    def entries(at):
        named, numbered = struct.unpack_from("<HH", data, at + 12)
        for i in range(named + numbered):
            yield struct.unpack_from("<II", data, at + 16 + 8 * i)

    found = {}
    for kind, names in entries(root):
        if kind not in (RT_ICON, RT_GROUP_ICON):
            continue
        for name, languages in entries(root + (names & 0x7FFFFFFF)):
            for _, leaf in entries(root + (languages & 0x7FFFFFFF)):
                rva, size = struct.unpack_from("<II", data, root + leaf)
                start = offset(rva)
                found.setdefault(kind, {})[name] = data[start : start + size]
    return found


def problem(path):
    with open(path, "rb") as handle:
        data = handle.read()
    if len(data) < 0x40 or data[:2] != b"MZ":
        return "is not a Windows program"
    found = resources(data)
    groups = found.get(RT_GROUP_ICON)
    if not groups:
        return "has no icon"
    for group in groups.values():
        sizes = set()
        for i in range(struct.unpack_from("<H", group, 4)[0]):
            width, ident = struct.unpack_from("<B11xH", group, 6 + 14 * i)
            side = width or 256
            image = found.get(RT_ICON, {}).get(ident)
            if image is None:
                return f"lists a {side}-pixel icon it does not carry"
            if side < 256 and image.startswith(b"\x89PNG"):
                return f"stores its {side}-pixel icon as PNG"
            sizes.add(side)
        missing = {16, 32, 48, 256} - sizes
        if missing:
            return f"has no icon of {sorted(missing)} pixels"
    return None


failed = False
for path in sys.argv[1:]:
    what = problem(path)
    print(f"{path}: {what or 'icon ok'}")
    failed |= what is not None
sys.exit(1 if failed or len(sys.argv) < 2 else 0)
