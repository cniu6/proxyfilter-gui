#!/usr/bin/env bash
# Windows 7 installers with a browser inside, so that nothing else has to be
# installed for the window: one for 32-bit and one for 64-bit Windows.
#
# The browser is Supermium (https://github.com/win32ss/supermium), open-source
# Chromium kept working on Windows XP and later. The release and its SHA-256 are
# pinned here; a download that differs stops the build. To move to a newer one,
# change the version, the tag and both checksums together, and the version in
# third-party/components.toml. The program starts it with everything but this
# computer unreachable (crates/proxyfilter/src/shell.rs).
#
# Needs: makensis, unzip, curl, python3, and the windows7 web-portable ZIPs from
# build-win7.sh. --browser uses an archive already on disk instead of downloading;
# it must still match the checksum. Nothing is signed, uploaded or published here.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
source "$here/unix/version.sh"

browser_version=150.0.7871.323
browser_tag=v150-r4
arch=
packages=
out=$root/dist
browser_zip=
while [ $# -gt 0 ]; do
    case $1 in
        --arch) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; arch=$2; shift 2 ;;
        --packages) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; packages=$2; shift 2 ;;
        --out) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; out=$2; shift 2 ;;
        --browser) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; browser_zip=$2; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
case $arch in
    x64) bits=64; machine=8664; define=CLI_X64
        sha256=0012eebebd28308d1b188ea0e10b0ae6e52ce5c8ec56039c26e4383e9aee63a9 ;;
    x86) bits=32; machine=014c; define=CLI_X86
        sha256=02d294ba574970bff7808e53d440ed13cbd18e4f7d2abf6cd2429505469458b5 ;;
    *) echo "--arch must be x64 or x86" >&2; exit 2 ;;
esac
[ -n "$packages" ] || { echo "pass --packages <dir>" >&2; exit 2; }
proxyfilter_versions "$root/Cargo.toml"
version=$PF_DISPLAY_VERSION

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

name=ProxyFilterGUI-$version-windows7-$arch-web-portable
zip=$(find "$packages" -type f -name "$name.zip" -print -quit)
[ -n "$zip" ] || { echo "missing $name.zip under $packages" >&2; exit 1; }
unzip -q "$zip" -d "$stage/program"
payload=$stage/program/$name
[ -f "$payload/proxyfilter.exe" ] || { echo "$name.zip has no proxyfilter.exe" >&2; exit 1; }

archive=supermium_${browser_version%%.*}_${bits}_nonsetup.zip
if [ -z "$browser_zip" ]; then
    browser_zip=$stage/$archive
    curl -fL --retry 3 --retry-delay 5 -o "$browser_zip" \
        "https://github.com/win32ss/supermium/releases/download/$browser_tag/$archive"
fi
echo "$sha256  $browser_zip" | sha256sum -c -
unzip -q "$browser_zip" -d "$stage/unpacked"
# The folder that holds chrome.exe, however the archive wraps it.
found=$(find "$stage/unpacked" -type f -iname chrome.exe -printf '%d %h\n' | LC_ALL=C sort -n | head -n 1)
[ -n "$found" ] || { echo "$archive has no chrome.exe" >&2; exit 1; }
browser=$payload/browser
mv "${found#* }" "$browser"
# The browser must be built for the computers this installer is for.
python3 -I - "$browser/chrome.exe" "$machine" <<'EOF'
import struct, sys
with open(sys.argv[1], "rb") as program:
    head = program.read(4096)
machine = struct.unpack_from("<H", head, struct.unpack_from("<I", head, 0x3C)[0] + 4)[0]
if machine != int(sys.argv[2], 16):
    sys.exit(f"chrome.exe is for machine {machine:04x}, expected {sys.argv[2]}")
EOF
# Keep the browser's own texts only in the languages this program speaks.
find "$browser" -type f -ipath '*/locales/*' | while IFS= read -r file; do
    base=${file##*/}
    base=${base%%.*}
    base=${base%%_*}
    case $base in
        en-US | zh-CN | zh-TW | ja | es | es-419 | de | ko | fr | ru | tr | pt-BR | he | uk | ar) ;;
        *) rm -- "$file" ;;
    esac
done
[ -n "$(find "$browser" -type f -iname 'en-US.pak' -print -quit)" ] ||
    { echo "$archive: no English texts left; its layout changed" >&2; exit 1; }
# Also the mark by which the installer knows the folder is its own to remove.
printf '%s\r\n' \
    "Supermium $browser_version (open-source Chromium, BSD-3-Clause)" \
    "https://github.com/win32ss/supermium/releases/tag/$browser_tag" \
    "Only used for the ProxyFilterGUI window. Credits: chrome://credits" \
    > "$browser/proxyfilter-bundled.txt"
du -sh "$browser"
ls "$browser"

mkdir -p "$out"
out=$(cd "$out" && pwd)
setup=$out/ProxyFilterGUI-$version-windows7-$arch-setup.exe
makensis -V2 -INPUTCHARSET UTF8 \
    "-DVERSION=$version" "-DNUMERIC_VERSION=$PF_NUMERIC_VERSION" \
    "-DWIN7_BROWSER=$arch" "-D$define=$payload" \
    "-DOUT_FILE=$setup" "$here/ProxyFilterGUI.nsi"
python3 -I "$here/check-windows-icon.py" "$setup"
ls -l "$setup"
sha256sum "$setup"
