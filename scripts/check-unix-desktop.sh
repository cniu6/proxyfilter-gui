#!/usr/bin/env bash
# Native desktop verification. Writes Cargo intermediates and temporary test data only.
#   bash scripts/check-unix-desktop.sh [--release] [--preflight]
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
profile=debug
preflight=0
for argument in "$@"; do
    case "$argument" in
        --release) profile=release ;;
        --preflight) preflight=1 ;;
        *) printf 'Unsupported option: %s\n' "$argument" >&2; exit 64 ;;
    esac
done
require_tool() {
    command -v "$1" >/dev/null 2>&1 || { printf 'Missing build tool: %s\n' "$1" >&2; exit 1; }
}
for tool in git rustc cargo python3 file; do require_tool "$tool"; done
os=$(uname -s)
sysroot=${PF_LINUX_SYSROOT:-}
if [[ -n "$sysroot" && "$os" != Linux ]]; then
    printf 'PF_LINUX_SYSROOT requires a native Linux host.\n' >&2
    exit 64
fi
case "$os" in
    Linux)
        require_tool pkg-config
        require_tool cc
        require_tool readelf
        for pc in fontconfig xkbcommon xkbcommon-x11 wayland-client; do
            pkg-config --exists "$pc" || { printf 'Missing pkg-config entry: %s (see docs/UNIX_PACKAGING.md)\n' "$pc" >&2; exit 1; }
        done
        if [ -n "$sysroot" ]; then
            sysroot=$(cd "$sysroot" && pwd -P)
            case $(uname -m) in
                x86_64) multiarch=x86_64-linux-gnu; loader=ld-linux-x86-64.so.2 ;;
                aarch64) multiarch=aarch64-linux-gnu; loader=ld-linux-aarch64.so.1 ;;
                *) printf 'Unsupported Linux sysroot architecture\n' >&2; exit 64 ;;
            esac
            dev="$sysroot/usr/lib/$multiarch"
            runtime="$sysroot/lib/$multiarch"
            for f in "$runtime/$loader" "$runtime/libc.so.6" "$dev"/{Scrt1.o,libc.so,libm.so,libstdc++.so,libxcb.so,libxkbcommon.so,libxkbcommon-x11.so}; do
                [ -f "$f" ] || { printf 'Incomplete Linux sysroot, missing %s\n' "$f" >&2; exit 1; }
            done
        fi
        ;;
    Darwin)
        for tool in xcodebuild xcrun plutil; do require_tool "$tool"; done
        xcrun --sdk macosx --show-sdk-path >/dev/null
        xcrun --sdk macosx --find swiftc >/dev/null
        xcrun --sdk macosx metal --version >/dev/null 2>&1 || { printf 'Install the Xcode Metal Toolchain component before compiling GPUI.\n' >&2; exit 1; }
        export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
        bash macos/NetworkExtension/build.sh --check
        ;;
    *) printf 'Expected a native Linux or macOS host.\n' >&2; exit 1 ;;
esac
bash installer/unix/check.sh
if [ "$preflight" = 1 ]; then exit 0; fi
cargo test --locked --workspace
cargo check --locked --all-targets --all-features -p proxyfilter-engine
if [ "$os" = Linux ]; then
    cargo clippy --locked --workspace --all-targets -- -D warnings
fi
# Parse Cargo's artifact stream, including custom target dirs and profiles. This
# rejects a stale binary left behind by another target or a headless test run.
cmd=(cargo rustc --locked -p proxyfilter --bin proxyfilter --message-format=json-render-diagnostics)
if [ "$profile" = release ]; then cmd+=(--release); fi
# Scope the link options to the final executable. Build scripts and tests run on the host.
if [ -n "$sysroot" ]; then
    cmd+=(-- -L "native=$dev" -L "native=$runtime" -C "link-arg=--sysroot=$sysroot" -C "link-arg=-B$dev/")
fi
binary=$("${cmd[@]}" | python3 -I -c '
import json, sys
files = [row["executable"] for row in map(json.loads, sys.stdin)
         if row.get("reason") == "compiler-artifact" and row["target"]["name"] == "proxyfilter"
         and "bin" in row["target"]["kind"] and "desktop" in row["features"] and row.get("executable")]
if len(files) != 1:
    sys.exit("Expected one desktop binary")
print(files[0])')
if [ "$os" = Linux ]; then
    python3 -I scripts/check-elf.py "$binary"
else
    xcrun lipo "$binary" -verify_arch "$(uname -m)"
fi
exercise_binary() {
    python3 -I scripts/check-build-metadata.py --binary "$1"
    python3 -I scripts/check-proxy-ports.py "$1"
}
exercise_binary "$binary"
if [ -n "$sysroot" ]; then
    # Verify the same binary with the baseline loader. Keep its libraries out
    # of Cargo, Python, bash and every unrelated process on the host.
    work=$(mktemp -d "${TMPDIR:-/tmp}/proxyfilter-runtime.XXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    run=("$runtime/$loader" --inhibit-cache --library-path "$runtime:$dev")
    "${run[@]}" --list "$binary" | python3 -I -c '
from pathlib import Path
import sys
root = Path(sys.argv[1]).resolve()
for line in sys.stdin:
    if " => " in line and not line.strip().startswith("/"):
        library = Path(line.split(" => ", 1)[1].rsplit(" (", 1)[0]).resolve(strict=True)
        if root not in library.parents:
            sys.exit(f"Library outside the requested runtime: {library.name}")' "$sysroot"
    printf '#!/usr/bin/env bash\nexec ' > "$work/launch"
    printf '%q ' "${run[@]}" "$binary" >> "$work/launch"
    printf '"$@"\n' >> "$work/launch"
    chmod 700 "$work/launch"
    exercise_binary "$work/launch"
fi
printf 'Verified native %s desktop binary: %s\n' "$os" "$binary"
