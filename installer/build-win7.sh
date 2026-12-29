#!/usr/bin/env bash
# Portable ZIP for Windows 7 SP1 / 8.1, 64-bit and 32-bit.
#
# The window needs Windows 10 1803 or later (see installer/ProxyFilterGUI.nsi), so
# these packages show the same interface in a Chrome or Edge window instead.
# Rust's *-win7-windows-gnu targets are tier 3 and ship no standard library, so a pinned nightly builds std from
# source. MinGW links against msvcrt.dll, which old systems already have.
#
# Needs: the pinned nightly with rust-src, mingw-w64, zip, and the interface built
# by scripts/build-web.sh, its folder named in PF_WEB_BUNDLE. Drivers come from
# installer/fetch_drivers.ps1 -OutDir <dir> -Arch amd64|x86, passed as --drivers.
# Nothing is signed, uploaded or published here.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
source "$here/unix/version.sh"

# Older than Rust 1.101, which moved *-windows-gnu to native thread storage
# (see the check below).
toolchain=${PROXYFILTER_WIN7_TOOLCHAIN:-nightly-2026-09-01}
arch=x64
out=$root/dist
drivers=
skip_drivers=0
while [ $# -gt 0 ]; do
    case $1 in
        --arch) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; arch=$2; shift 2 ;;
        --out) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; out=$2; shift 2 ;;
        --drivers) [ $# -ge 2 ] || { echo "missing value for $1" >&2; exit 2; }; drivers=$2; shift 2 ;;
        --skip-drivers) skip_drivers=1; shift ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
case $arch in
    x64) triple=x86_64-win7-windows-gnu; cross=x86_64-w64-mingw32; driver_arch=amd64; sys=WinDivert64.sys ;;
    x86) triple=i686-win7-windows-gnu; cross=i686-w64-mingw32; driver_arch=x86; sys=WinDivert32.sys ;;
    *) echo "--arch must be x64 or x86" >&2; exit 2 ;;
esac
if [ "$skip_drivers" -eq 0 ] && [ -z "$drivers" ]; then
    echo "pass --drivers <dir> (from fetch_drivers.ps1) or --skip-drivers" >&2
    exit 2
fi
if [ -z "${PF_WEB_BUNDLE:-}" ]; then
    echo "run scripts/build-web.sh and set PF_WEB_BUNDLE to the folder it names" >&2
    exit 2
fi
PF_WEB_BUNDLE=$(cd "$PF_WEB_BUNDLE" && pwd)
export PF_WEB_BUNDLE
# The notices page shows Wintun's license from the driver archive.
unset PROXYFILTER_WINTUN_LICENSE
if [ "$skip_drivers" -eq 0 ]; then
    drivers=$(cd "$drivers" && pwd)
    export PROXYFILTER_WINTUN_LICENSE="$drivers/$driver_arch/Wintun-LICENSE.txt"
fi
proxyfilter_versions "$root/Cargo.toml"

env_triple=${triple//-/_}
target=${CARGO_TARGET_DIR:-$root/target}
(
    cd "$root"
    export "CC_$env_triple=$cross-gcc" "AR_$env_triple=$cross-ar"
    cargo "+$toolchain" build --locked --release -p proxyfilter --no-default-features \
        --features web-shell --bin proxyfilter -Z build-std=std,panic_abort --target "$triple"
)
exe=$target/$triple/release/proxyfilter.exe

# A single import that Windows 7 lacks stops the program before it starts, so
# check the finished file rather than trusting the target name.
"$here/check-win7-imports.sh" "$cross-objdump" "$exe"
# Native thread storage needs GNU ld 2.44. With the 2.41 of Ubuntu 24.04 the
# program links, passes every check and dies with an access violation as it
# starts (rust-lang/rust#159021). Wine does not show it.
# No grep -q: it would end the pipe early and pipefail would hide the match.
if "$cross-objdump" -d "$exe" | grep -E '%gs:0x58|%fs:0x2c' >/dev/null; then
    echo "$exe uses native thread storage; build it with a compiler older than Rust 1.101" >&2
    exit 1
fi
# The shortcut, the taskbar and the list of installed programs show the icon
# compiled into the program.
"$cross-objdump" -h "$exe" | grep -q ' \.rsrc ' || { echo "$exe has no icon resource" >&2; exit 1; }

name=ProxyFilterGUI-$PF_DISPLAY_VERSION-windows7-$arch-web-portable
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
dir=$stage/$name
mkdir -p "$dir"
cp "$exe" "$dir/proxyfilter.exe"
cp "$root/agent-readme.md" "$dir/agent-readme.md"
cp "$root/LICENSE" "$dir/LICENSE.txt"
sed 's/\r$//; s/$/\r/' "$root/THIRD-PARTY-NOTICES.txt" > "$dir/THIRD-PARTY-NOTICES.txt"
# CRLF: Windows 7 Notepad does not break lines on LF alone.
sed 's/\r$//; s/$/\r/' "$here/README-windows7.txt" > "$dir/README-windows7.txt"
if [ "$skip_drivers" -eq 0 ]; then
    mkdir -p "$dir/drivers/$driver_arch"
    for file in wintun.dll WinDivert.dll "$sys" WinpkFilter.msi; do
        cp "$drivers/$driver_arch/$file" "$dir/drivers/$driver_arch/$file"
    done
    cp "$drivers/$driver_arch/Wintun-LICENSE.txt" "$drivers/$driver_arch/WinDivert-LICENSE.txt" "$dir/"
    sed 's/\r$//; s/$/\r/' "$here/WinpkFilter-NOTICE.txt" > "$dir/WinpkFilter-NOTICE.txt"
fi
mkdir -p "$out"
out=$(cd "$out" && pwd)
rm -f "$out/$name.zip"
(cd "$stage" && zip -q -r -X "$out/$name.zip" "$name")
# The program alone, as one file: the interface is built in, the drivers are not.
cp "$exe" "$out/$name.exe"
sha256sum "$out/$name.zip" "$out/$name.exe"
