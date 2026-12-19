#!/usr/bin/env bash
# Download the pinned appimagetool and AppImage runtime for one Linux
# architecture and check them against fixed SHA-256 sums. Bash 3.2 compatible.
# Never runs what it downloads; build-unix.sh runs the tool later.
# Usage: installer/unix/fetch-appimage-tools.sh --arch x64|arm64 --dir DIR
#        Prints the two paths as PF_APPIMAGETOOL=... and PF_APPIMAGE_RUNTIME=...
set -euf -o pipefail
umask 022

# appimagetool 1.9.1 and type2-runtime 20251108, both from their GitHub releases.
TOOL_VERSION=1.9.1
RUNTIME_VERSION=20251108
TOOL_X64=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
TOOL_ARM64=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
RUNTIME_X64=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
RUNTIME_ARM64=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444

die() { printf 'fetch-appimage-tools.sh: %s\n' "$*" >&2; exit 64; }

arch=
dir=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --arch) [ "$#" -ge 2 ] || die "--arch needs a value"; arch=$2; shift 2 ;;
    --dir) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--dir needs a value"; dir=$2; shift 2 ;;
    *) die "unknown option: $1" ;;
  esac
done

case "$arch" in
  x64) machine=x86_64; tool_sum=$TOOL_X64; runtime_sum=$RUNTIME_X64 ;;
  arm64) machine=aarch64; tool_sum=$TOOL_ARM64; runtime_sum=$RUNTIME_ARM64 ;;
  *) die "--arch must be x64 or arm64" ;;
esac
[ -n "$dir" ] || die "specify --dir"
command -v curl >/dev/null 2>&1 || die "curl is required"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum -- "$1" | cut -d' ' -f1
  else shasum -a 256 -- "$1" | cut -d' ' -f1; fi
}

# Download to a temporary name and keep the file only when its sum matches.
fetch() { # url destination sum
  partial="$2.partial"
  rm -f -- "$partial"
  curl -fsSL --retry 3 --proto '=https' --tlsv1.2 -o "$partial" "$1" || die "download failed: $1"
  actual=$(sha256 "$partial")
  if [ "$actual" != "$3" ]; then
    rm -f -- "$partial"
    die "checksum mismatch for ${2##*/}"
  fi
  chmod 0755 -- "$partial"
  mv -f -- "$partial" "$2"
}

mkdir -p -- "$dir"
dir=$(cd -- "$dir" && pwd -P)
tool="$dir/appimagetool-$TOOL_VERSION-$machine.AppImage"
runtime="$dir/runtime-$RUNTIME_VERSION-$machine"
fetch "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VERSION/appimagetool-$machine.AppImage" \
  "$tool" "$tool_sum"
fetch "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION/runtime-$machine" \
  "$runtime" "$runtime_sum"
printf 'PF_APPIMAGETOOL=%s\nPF_APPIMAGE_RUNTIME=%s\n' "$tool" "$runtime"
