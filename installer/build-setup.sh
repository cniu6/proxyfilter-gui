#!/usr/bin/env bash
# The one Windows installer: it carries the graphical app for x64 and ARM64 and
# the browser-window version for Windows 7/8/8.1 (x64 and x86), and installs the
# one that runs on the computer at hand.
#
# Input: a folder holding the four portable ZIPs of one version, from
# installer/build.ps1 (x64, arm64) and installer/build-win7.sh (x64, x86).
# Needs: NSIS 3 (makensis), unzip. Nothing is signed, uploaded or published.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
source "$here/unix/version.sh"

packages=
out=$root/dist
while [ $# -gt 0 ]; do
    case $1 in
        --packages) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; packages=$2; shift 2 ;;
        --out) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; out=$2; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
[ -n "$packages" ] || { echo "pass --packages <folder with the four portable ZIPs>" >&2; exit 2; }
[ -d "$packages" ] || { echo "missing directory: $packages" >&2; exit 2; }
proxyfilter_versions "$root/Cargo.toml"
version=$PF_DISPLAY_VERSION

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# unpack <zip name> <payload name> <folder inside the zip, or .>
unpack() {
    local zip
    zip=$(find "$packages" -type f -name "$1" -print -quit)
    [ -n "$zip" ] || { echo "missing $1 under $packages" >&2; exit 1; }
    mkdir "$stage/$2"
    unzip -q "$zip" -d "$stage/$2"
    [ -f "$stage/$2/$3/proxyfilter.exe" ] || { echo "$1 has no proxyfilter.exe" >&2; exit 1; }
}
unpack "ProxyFilterGUI-$version-windows-x64-portable.zip" gui-x64 .
unpack "ProxyFilterGUI-$version-windows-arm64-portable.zip" gui-arm64 .
for arch in x64 x86; do
    name=ProxyFilterGUI-$version-windows7-$arch-web-portable
    unpack "$name.zip" "cli-$arch" "$name"
done

# The programs the installer carries, and then the installer, must show the icon.
python3 -I "$here/check-windows-icon.py" \
    "$stage/gui-x64/proxyfilter.exe" "$stage/gui-arm64/proxyfilter.exe" \
    "$stage/cli-x64/ProxyFilterGUI-$version-windows7-x64-web-portable/proxyfilter.exe" \
    "$stage/cli-x86/ProxyFilterGUI-$version-windows7-x86-web-portable/proxyfilter.exe"

mkdir -p "$out"
out=$(cd "$out" && pwd)
setup=$out/ProxyFilterGUI-$version-windows-setup.exe
makensis -V2 -INPUTCHARSET UTF8 \
    "-DVERSION=$version" "-DNUMERIC_VERSION=$PF_NUMERIC_VERSION" \
    "-DGUI_X64=$stage/gui-x64" "-DGUI_ARM64=$stage/gui-arm64" \
    "-DCLI_X64=$stage/cli-x64/ProxyFilterGUI-$version-windows7-x64-web-portable" \
    "-DCLI_X86=$stage/cli-x86/ProxyFilterGUI-$version-windows7-x86-web-portable" \
    "-DOUT_FILE=$setup" "$here/ProxyFilterGUI.nsi"
python3 -I "$here/check-windows-icon.py" "$setup"
sha256sum "$setup"
