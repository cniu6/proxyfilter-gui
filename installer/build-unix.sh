#!/usr/bin/env bash
# Package prebuilt proxyfilter binaries for Linux/macOS. Bash 3.2 compatible.
# No cargo, no execution, no install, no system configuration, no upload.
# Usage: installer/build-unix.sh --target linux-x64 --binary-dir BIN --out OUT [--build-only]
#        installer/build-unix.sh --check --target linux-x64 [--binary-dir BIN]
#        BIN/<target>/proxyfilter or BIN/<triple>/proxyfilter must exist.
set -euf -o pipefail
umask 022

app=ProxyFilterGUI
version=
version_set=0
out=
bindir=
build_only=0
check_only=0
targets=
work=

die() { printf 'build-unix.sh: %s\n' "$*" >&2; exit 64; }
usage() { sed -n '2,6p' "$0" | sed 's/^# \{0,1\}//'; }

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) [ "$#" -ge 2 ] || die "--version needs a value"; version=$2; version_set=1; shift 2 ;;
    --out) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--out needs a value"; out=$2; shift 2 ;;
    --binary-dir) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--binary-dir needs a value"; bindir=$2; shift 2 ;;
    --target)
      [ "$#" -ge 2 ] || die "--target needs a value"
      case " $targets " in *" $2 "*) die "duplicate target" ;; esac
      case "$2" in linux-x64|linux-arm64|macos-x64|macos-arm64) targets="$targets $2" ;; *) die "invalid target" ;; esac
      shift 2 ;;
    --check) check_only=1; shift ;;
    --build-only) build_only=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown option: $1" ;;
  esac
done

[ -n "$targets" ] || die "specify at least one --target"
here=$(cd -- "$(dirname -- "$0")" && pwd)
root=$(cd -- "$here/.." && pwd)
guide="$root/agent-readme.md"
license="$root/LICENSE"
[ -f "$guide" ] && [ -f "$license" ] || die "agent-readme.md and LICENSE are required in repo root"

source "$here/unix/version.sh"
if [ "$version_set" -eq 0 ]; then
  proxyfilter_versions "$root/Cargo.toml" || die "invalid workspace version"
else
  proxyfilter_versions "$root/Cargo.toml" "$version" || die "invalid --version"
fi
version=$PF_DISPLAY_VERSION
if [ "$check_only" -eq 1 ]; then
  [ -z "$out" ] && [ "$build_only" -eq 0 ] || die "--check does not accept --out or --build-only"
else
  [ -n "$out" ] && [ -n "$bindir" ] || die "specify --out and --binary-dir"
fi
if [ -n "$bindir" ]; then
  bindir=$(cd -- "$bindir" && pwd -P) || die "cannot resolve --binary-dir"
fi

# tool target os arch triple deb_arch
target_info() {
  case "$1" in
    linux-x64)    printf '%s\n' linux x64 x86_64-unknown-linux-gnu amd64 ;;
    linux-arm64)  printf '%s\n' linux arm64 aarch64-unknown-linux-gnu arm64 ;;
    macos-x64)    printf '%s\n' macos x64 x86_64-apple-darwin - ;;
    macos-arm64)  printf '%s\n' macos arm64 aarch64-apple-darwin - ;;
    *) return 1 ;;
  esac
}

check_binary() { # file target triple
  command -v file >/dev/null 2>&1 || die "'file' is required to verify binary architecture"
  [ ! -L "$1" ] || die 'expected a regular executable'
  desc=$(LC_ALL=C file -b -- "$1")
  case "$desc" in
    *executable*) ;;
    *) die "expected an executable, got: $desc" ;;
  esac
  case "$2" in
    linux-x64)
      printf '%s' "$desc" | grep -q 'ELF 64-bit' && printf '%s' "$desc" | grep -Eq 'x86-64|AMD 64' || die "binary is not linux-x64: $desc" ;;
    linux-arm64)
      printf '%s' "$desc" | grep -q 'ELF 64-bit' && printf '%s' "$desc" | grep -Eq 'aarch64|ARM aarch64' || die "binary is not linux-arm64: $desc" ;;
    macos-x64)
      printf '%s' "$desc" | grep -q 'Mach-O 64-bit' && printf '%s' "$desc" | grep -q 'x86_64' || die "binary is not macos-x64: $desc" ;;
    macos-arm64)
      printf '%s' "$desc" | grep -q 'Mach-O 64-bit' && printf '%s' "$desc" | grep -q 'arm64' || die "binary is not macos-arm64: $desc" ;;
  esac
}

fill() { sed -e "s/__VERSION__/$version/g" -e "s/__BUILD__/$PF_NUMERIC_VERSION/g" "$1"; }

binary_for() {
  for candidate in "$bindir/$1/proxyfilter" "$bindir/$2/proxyfilter"; do
    if [ -f "$candidate" ]; then printf '%s\n' "$candidate"; return 0; fi
  done
  die "no binary for $1 under $bindir"
}

# Validate every requested target before opening an output path.
for t in $targets; do
  info=$(target_info "$t") || die "unsupported target"
  set -- $info
  if [ -n "$bindir" ]; then
    bin=$(binary_for "$t" "$3") || exit 64
    check_binary "$bin" "$t"
  fi
  if [ "$check_only" -eq 1 ]; then
    printf '%s (Cargo %s) %s\n' "$app-$version-$t-portable" "$PF_NUMERIC_VERSION" "$3"
  fi
done
if [ "$check_only" -eq 1 ]; then exit 0; fi
case "$out" in /|.|..|"${HOME:-}") die "refuse unsafe --out" ;; esac
mkdir -p -- "$out"
out=$(cd -- "$out" && pwd -P) || die "cannot resolve --out"
case "$out" in /|"${HOME:-}"|"$root"|"$bindir") die "refuse unsafe output directory" ;; esac
work=$(mktemp -d "${TMPDIR:-/tmp}/proxyfilter-unix.XXXXXX") || die "mktemp failed"
trap 'rm -rf -- "$work"' EXIT
trap 'exit 1' HUP INT TERM


for t in $targets; do
  info=$(target_info "$t") || die "unsupported --target: $t"
  set -- $info
  os=$1; arch=$2; triple=$3
  bin=$(binary_for "$t" "$triple") || exit 64
  base="$app-$version-$os-$arch-portable"
  stage="$work/$app-$version-$os-$arch"
  mkdir -p -- "$stage"
  cp -- "$bin" "$stage/proxyfilter"
  cp -- "$guide" "$stage/agent-readme.md"
  cp -- "$license" "$stage/LICENSE"
  chmod 0755 -- "$stage/proxyfilter"
  chmod 0644 -- "$stage/agent-readme.md" "$stage/LICENSE"
  tar -czf "$out/$base.tar.gz" -C "$work" "${stage##*/}"

  # The raw updater asset and the extracted application folder have distinct names.
  cp -- "$bin" "$out/$base"
  chmod 0755 -- "$out/$base"

  if [ "$build_only" -eq 1 ]; then continue; fi

  if [ "$os" = linux ]; then
    command -v dpkg-deb >/dev/null 2>&1 || die "dpkg-deb not found; use --build-only"
    deb_arch=$(target_info "$t" | sed -n '4p')
    pkg="$work/deb-$t"
    mkdir -p -- "$pkg/DEBIAN" "$pkg/opt/proxyfiltergui" \
      "$pkg/usr/share/applications" "$pkg/usr/share/icons/hicolor/128x128/apps" \
      "$pkg/usr/share/doc/proxyfiltergui"
    # The builder may be newer than the distribution receiving this package.
    command -v readelf >/dev/null 2>&1 || die "readelf (binutils) required for .deb metadata"
    versions=$(LC_ALL=C readelf --version-info "$bin") || die "cannot read ELF version requirements"
    glibc=$(printf '%s\n' "$versions" | { grep -Eo 'GLIBC_[0-9]+(\.[0-9]+)+' || true; } | sort -Vu | tail -n 1)
    minimum=
    if [ -n "$glibc" ]; then minimum=" (>= ${glibc#GLIBC_})"; fi
    fill "$here/unix/debian/control" | sed -e "s/__DEB_ARCH__/$deb_arch/" \
      -e "s/__GLIBC__/$minimum/" > "$pkg/DEBIAN/control"
    cp -- "$bin" "$pkg/opt/proxyfiltergui/proxyfilter"
    cp -- "$guide" "$pkg/opt/proxyfiltergui/agent-readme.md"
    cp -- "$license" "$pkg/opt/proxyfiltergui/LICENSE"
    cp -- "$license" "$pkg/usr/share/doc/proxyfiltergui/copyright"
    cp -- "$here/unix/linux/ProxyFilterGUI.desktop" "$pkg/usr/share/applications/proxyfiltergui.desktop"
    cp -- "$root/crates/proxyfilter/resources/icons/logo-128.png" "$pkg/usr/share/icons/hicolor/128x128/apps/proxyfiltergui.png"
    find "$pkg" -type f -exec chmod 0644 {} +
    (cd -- "$pkg" && find opt usr -type f -print | LC_ALL=C sort | xargs md5sum) > "$pkg/DEBIAN/md5sums"
    chmod 0755 -- "$pkg/opt/proxyfiltergui/proxyfilter"
    dpkg-deb --root-owner-group --build "$pkg" "$out/$app-$version-linux-$arch.deb"
  else
    command -v pkgbuild >/dev/null 2>&1 || die "pkgbuild not found; use --build-only"
    appbundle="$work/$t/Applications/ProxyFilterGUI.app"
    mkdir -p -- "$appbundle/Contents/MacOS" "$appbundle/Contents/Resources"
    cp -- "$bin" "$appbundle/Contents/MacOS/proxyfilter"
    cp -- "$guide" "$appbundle/Contents/MacOS/agent-readme.md"
    cp -- "$license" "$appbundle/Contents/MacOS/LICENSE"
    source "$here/unix/macos/icon.sh"
    proxyfilter_icon "$root" "$work/$t" "$appbundle"
    fill "$here/unix/macos/Info.plist" > "$appbundle/Contents/Info.plist"
    find "$appbundle" -type f -exec chmod 0644 {} +
    chmod 0755 -- "$appbundle/Contents/MacOS/proxyfilter"
    plutil -lint "$appbundle/Contents/Info.plist"
    pkgbuild --root "$work/$t/Applications" --identifier com.proxyfiltergui.desktop \
      --version "$version" --install-location /Applications \
      "$out/$app-$version-macos-$arch.pkg"
  fi
done

printf 'Version: %s\nTargets:%s\n' "$version" "$targets"
