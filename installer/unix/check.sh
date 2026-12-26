#!/usr/bin/env bash
# Read-only checks. Do not invoke tar, pkgbuild, dpkg-deb, NSIS or the application.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
source "$here/version.sh"
proxyfilter_versions "$root/Cargo.toml"
version=$PF_DISPLAY_VERSION
numeric=$PF_NUMERIC_VERSION
for script in "$here/version.sh" "$here/identifiers.sh" "$here/linux/icons.sh" "$here/../build-unix.sh" "$here/fetch-appimage-tools.sh" "$here/../build-win7.sh" "$here/../build-setup.sh" "$here/../check-win7-imports.sh" "$here/macos/icon.sh" "$root/macos/NetworkExtension/build.sh" "$here/smoke-test.sh" "$root/scripts/check-unix-desktop.sh" "$root/scripts/check-macos-ne.sh"; do
    bash -n "$script"
done
# BSD chmod stops reading options at the mode, so `chmod 0755 -- f` treats
# `--` as a file on macOS. The packaging scripts must not use that form.
if grep -nE 'chmod [0-7]{3,4} --' "$here/../build-unix.sh" "$here/fetch-appimage-tools.sh" "$here/../build-win7.sh" "$here/../build-setup.sh" "$here/../check-win7-imports.sh"; then
    echo 'chmod MODE -- FILE fails on macOS; drop the --' >&2
    exit 1
fi
for bad in '' '../escape' '0.1' '0.001' '00.0.1' '0.01-beta' 'v0.01' '1.0.0+suffix' '1x0x0' '1 2 3'; do
    if proxyfilter_versions "$root/Cargo.toml" "$bad" 2>/dev/null; then
        printf 'Invalid version accepted: %s\n' "$bad" >&2
        exit 1
    fi
done
for test_version in 0.01:0.0.1 0.09:0.0.9 0.10:0.0.10 2.1.0:2.1.0; do
    proxyfilter_versions "$root/Cargo.toml" "${test_version%:*}"
    [ "$PF_NUMERIC_VERSION" = "${test_version#*:}" ]
done
for target in linux-x64 linux-arm64 macos-x64 macos-arm64; do
    report=$(bash "$here/../build-unix.sh" --check --target "$target")
    [[ "$report" == *"ProxyFilterGUI-$version-$target-portable"* ]] || exit 1
    [[ "$report" == *"Cargo $numeric"* ]] || exit 1
done
python3 -I - "$here/../build-unix.sh" <<'PY'
from pathlib import Path
import struct
import subprocess
import sys
import tempfile


def check(target, *args, accepted=False):
    result = subprocess.run(['bash', sys.argv[1], '--check', '--target', target, *args],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode != (0 if accepted else 64):
        sys.exit(f'Unexpected preflight result for {target} {args}: {result.returncode}')


# Minimal object headers only. Never run an input or create a distribution file.
with tempfile.TemporaryDirectory(prefix='proxyfilter-input-') as directory:
    root = Path(directory)
    check('linux-x64', '--target', 'linux-x64')
    check('linux-x64', '--binary-dir', directory)
    check('linux-x64', '--binary-dir', '')
    check('linux-x64', '--build-only')
    check('linux-x64', '--out', str(root / 'unused'))
    for target, machine in [('linux-x64', 62), ('linux-arm64', 183),
                            ('macos-x64', 0x01000007), ('macos-arm64', 0x0100000c)]:
        binary = root / target / 'proxyfilter'
        binary.parent.mkdir()
        apple = target.startswith('macos')
        for kind in (1, 6 if apple else 3, 2):
            if apple:
                data = struct.pack('<IiiIIIII', 0xfeedfacf, machine, 3 if target.endswith('x64') else 0,
                                   kind, 0, 0, 0, 0)
            else:
                data = b'\x7fELF\x02\x01\x01' + bytes(9) + struct.pack(
                    '<HHIQQQIHHHHHH', kind, machine, 1, 0, 0, 0, 0, 64, 0, 0, 0, 0, 0)
            binary.write_bytes(data)
            check(target, '--binary-dir', directory, accepted=kind == 2)
        binary.rename(binary.with_name('fixture'))
        binary.symlink_to('fixture')
        check(target, '--binary-dir', directory)
    if (root / 'unused').exists():
        sys.exit('Unexpected output in check mode')
PY
if command -v desktop-file-validate >/dev/null 2>&1; then
    desktop-file-validate "$here/linux/ProxyFilterGUI.desktop"
fi
bash "$root/scripts/check-macos-ne.sh"
printf 'PASS Unix metadata and version checks (no packages written)\n'
