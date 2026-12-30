#!/usr/bin/env bash
# Package prebuilt proxyfilter binaries for Linux/macOS. Bash 3.2 compatible.
# No cargo, no execution, no install, no system configuration, no upload,
# no upload, and no signing unless asked (--sign-identity, below). Every target
# gets an installer and a portable build:
#   Linux:  .deb and .rpm; portable .tar.gz, plus an .AppImage when
#           --appimage-tool and --appimage-runtime are given
#   macOS:  .pkg and .dmg; portable .zip holding ProxyFilterGUI.app
# plus the raw "-portable" binary the in-app updater downloads. Installed and
# portable copies keep their settings in the per-user data directory, never
# beside the binary. --build-only writes only the portable files.
# The AppImage step runs the pinned appimagetool that
# installer/unix/fetch-appimage-tools.sh downloaded and checked.
# Usage: installer/build-unix.sh --target linux-x64 --binary-dir BIN --out OUT [--build-only]
#          [--appimage-tool TOOL --appimage-runtime RUNTIME]
#          [--sign-identity ID [--installer-identity ID [--notary-profile NAME]]]   (macOS)
#        installer/build-unix.sh --check --target linux-x64 [--binary-dir BIN]
#        BIN/<target>/proxyfilter or BIN/<triple>/proxyfilter must exist.
# macOS signing (opt-in; run on a Mac with your own Apple Developer account):
#   --sign-identity       "Developer ID Application: ..."  signs the .app (hardened
#                         runtime) and the .dmg   [env PF_SIGN_IDENTITY]
#   --installer-identity  "Developer ID Installer: ..."    signs the .pkg [env PF_INSTALLER_IDENTITY]
#   --notary-profile      notarytool keychain profile; notarizes and staples the
#                         .pkg and .dmg           [env PF_NOTARY_PROFILE]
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
appimage_tool=
appimage_runtime=
sign_identity=${PF_SIGN_IDENTITY:-}
installer_identity=${PF_INSTALLER_IDENTITY:-}
notary_profile=${PF_NOTARY_PROFILE:-}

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
    --appimage-tool) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--appimage-tool needs a value"; appimage_tool=$2; shift 2 ;;
    --appimage-runtime) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--appimage-runtime needs a value"; appimage_runtime=$2; shift 2 ;;
    --sign-identity) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--sign-identity needs a value"; sign_identity=$2; shift 2 ;;
    --installer-identity) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--installer-identity needs a value"; installer_identity=$2; shift 2 ;;
    --notary-profile) [ "$#" -ge 2 ] && [ -n "$2" ] || die "--notary-profile needs a value"; notary_profile=$2; shift 2 ;;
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
notices="$root/THIRD-PARTY-NOTICES.txt"
[ -f "$guide" ] && [ -f "$license" ] && [ -f "$notices" ] \
  || die "agent-readme.md, LICENSE and THIRD-PARTY-NOTICES.txt are required in repo root"

source "$here/unix/version.sh"
source "$here/unix/identifiers.sh"
source "$here/unix/linux/icons.sh"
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
# Both AppImage inputs or neither; an AppImage needs the installer step.
if [ -n "$appimage_tool$appimage_runtime" ]; then
  [ -n "$appimage_tool" ] && [ -n "$appimage_runtime" ] || die "--appimage-tool and --appimage-runtime go together"
  [ "$check_only" -eq 0 ] && [ "$build_only" -eq 0 ] || die "--appimage-tool cannot be combined with --check or --build-only"
  [ -f "$appimage_tool" ] && [ ! -L "$appimage_tool" ] || die "--appimage-tool must be a regular file"
  [ -f "$appimage_runtime" ] && [ ! -L "$appimage_runtime" ] || die "--appimage-runtime must be a regular file"
  appimage_tool=$(cd -- "$(dirname -- "$appimage_tool")" && pwd -P)/${appimage_tool##*/}
  appimage_runtime=$(cd -- "$(dirname -- "$appimage_runtime")" && pwd -P)/${appimage_runtime##*/}
fi

# Signing is opt-in and macOS only; reject combinations that cannot work before
# anything is written.
if [ -n "$sign_identity$installer_identity$notary_profile" ]; then
  case " $targets " in *" macos-"*) ;; *) die "signing options apply to macOS targets only" ;; esac
  if [ -n "$installer_identity" ]; then
    [ -n "$sign_identity" ] || die "--installer-identity needs --sign-identity"
    [ "$build_only" -eq 0 ] || die "--installer-identity signs the .pkg, which --build-only does not create"
  fi
  if [ -n "$notary_profile" ]; then
    [ -n "$sign_identity" ] && [ -n "$installer_identity" ] \
      || die "--notary-profile needs --sign-identity and --installer-identity"
    [ "$build_only" -eq 0 ] || die "--notary-profile cannot be combined with --build-only"
  fi
  if [ "$check_only" -eq 0 ]; then
    command -v codesign >/dev/null 2>&1 || die "codesign (macOS) is required for signing"
    if [ -n "$notary_profile" ]; then
      command -v xcrun >/dev/null 2>&1 || die "xcrun (Xcode command line tools) is required to notarize"
    fi
  fi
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

fill() {
  sed -e "s/__VERSION__/$version/g" -e "s/__BUILD__/$PF_NUMERIC_VERSION/g" \
    -e "s/__APP_ID__/$PF_BUNDLE_ID/g" "$1"
}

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
  if [ -n "$appimage_runtime" ]; then
    case "$t" in
      linux-*) check_binary "$appimage_runtime" "$t" ;;
    esac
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


# Build ProxyFilterGUI.app under $1 from binary $2. The icon needs macOS
# tools; --build-only on another system leaves it out.
make_app() { # parent binary
  appbundle="$1/ProxyFilterGUI.app"
  mkdir -p -- "$appbundle/Contents/MacOS" "$appbundle/Contents/Resources"
  cp -- "$2" "$appbundle/Contents/MacOS/proxyfilter"
  cp -- "$guide" "$appbundle/Contents/Resources/agent-readme.md"
  cp -- "$license" "$appbundle/Contents/Resources/LICENSE"
  cp -- "$notices" "$appbundle/Contents/Resources/THIRD-PARTY-NOTICES.txt"
  if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
    source "$here/unix/macos/icon.sh"
    proxyfilter_icon "$root" "$1" "$appbundle"
  elif [ "$build_only" -eq 0 ]; then
    die "sips and iconutil (macOS) are required for the app icon; use --build-only"
  fi
  fill "$here/unix/macos/Info.plist" > "$appbundle/Contents/Info.plist"
  find "$appbundle" -type f -exec chmod 0644 {} +
  chmod 0755 "$appbundle/Contents/MacOS/proxyfilter"
  if command -v plutil >/dev/null 2>&1; then plutil -lint "$appbundle/Contents/Info.plist"; fi
  if [ -n "$sign_identity" ]; then
    codesign --force --options runtime --timestamp --sign "$sign_identity" \
      "$appbundle/Contents/MacOS/proxyfilter"
    codesign --force --options runtime --timestamp --sign "$sign_identity" "$appbundle"
    codesign --verify --strict --deep "$appbundle"
  fi
}

# Submit one signed artifact to Apple's notary service and staple the ticket.
notarize() { # artifact
  local log
  log=$(xcrun notarytool submit "$1" --keychain-profile "$notary_profile" --wait 2>&1) \
    || { printf '%s\n' "$log" >&2; die "notarization failed for ${1##*/}"; }
  printf '%s\n' "$log" | grep -q 'status: Accepted' \
    || { printf '%s\n' "$log" >&2; die "notarization was not accepted for ${1##*/}"; }
  xcrun stapler staple "$1" >/dev/null
}

zip_app() { # parent archive
  if command -v ditto >/dev/null 2>&1; then
    ditto -c -k --sequesterRsrc --keepParent "$1/ProxyFilterGUI.app" "$2"
  else
    command -v zip >/dev/null 2>&1 || die "zip (or macOS ditto) is required for the macOS portable build"
    (cd -- "$1" && zip -qry -X "$2" ProxyFilterGUI.app)
  fi
}

for t in $targets; do
  info=$(target_info "$t") || die "unsupported --target: $t"
  set -- $info
  os=$1; arch=$2; triple=$3
  bin=$(binary_for "$t" "$triple") || exit 64
  base="$app-$version-$os-$arch-portable"

  # The raw updater asset; the in-app updater replaces only the binary of a
  # portable copy.
  cp -- "$bin" "$out/$base"
  chmod 0755 "$out/$base"

  if [ "$os" = linux ]; then
    stage="$work/$app-$version-$os-$arch"
    mkdir -p -- "$stage"
    cp -- "$bin" "$stage/proxyfilter"
    cp -- "$guide" "$stage/agent-readme.md"
    cp -- "$license" "$stage/LICENSE"
    cp -- "$notices" "$stage/THIRD-PARTY-NOTICES.txt"
    chmod 0755 "$stage/proxyfilter"
    chmod 0644 "$stage/agent-readme.md" "$stage/LICENSE" "$stage/THIRD-PARTY-NOTICES.txt"
    tar -czf "$out/$base.tar.gz" -C "$work" "${stage##*/}"
  else
    portable="$work/portable-$t"
    mkdir -p -- "$portable"
    make_app "$portable" "$bin"
    zip_app "$portable" "$out/$base.zip"
  fi

  if [ "$build_only" -eq 1 ]; then continue; fi

  if [ "$os" = linux ]; then
    command -v dpkg-deb >/dev/null 2>&1 || die "dpkg-deb not found; use --build-only"
    command -v rpmbuild >/dev/null 2>&1 || die "rpmbuild not found (install the rpm package); use --build-only"
    deb_arch=$(target_info "$t" | sed -n '4p')
    pkg="$work/deb-$t"
    mkdir -p -- "$pkg/DEBIAN" "$pkg/opt/proxyfiltergui" "$pkg/usr/bin" \
      "$pkg/usr/share/applications" \
      "$pkg/usr/share/doc/proxyfiltergui"
    # The builder may be newer than the distribution receiving this package.
    command -v readelf >/dev/null 2>&1 || die "readelf (binutils) required for package metadata"
    versions=$(LC_ALL=C readelf --version-info "$bin") || die "cannot read ELF version requirements"
    glibc=$(printf '%s\n' "$versions" | { grep -Eo 'GLIBC_[0-9]+(\.[0-9]+)+' || true; } | sort -Vu | tail -n 1)
    minimum=
    if [ -n "$glibc" ]; then minimum=" (>= ${glibc#GLIBC_})"; fi
    fill "$here/unix/debian/control" | sed -e "s/__DEB_ARCH__/$deb_arch/" \
      -e "s/__GLIBC__/$minimum/" > "$pkg/DEBIAN/control"
    cp -- "$bin" "$pkg/opt/proxyfiltergui/proxyfilter"
    cp -- "$guide" "$pkg/opt/proxyfiltergui/agent-readme.md"
    cp -- "$license" "$pkg/opt/proxyfiltergui/LICENSE"
    cp -- "$notices" "$pkg/opt/proxyfiltergui/THIRD-PARTY-NOTICES.txt"
    cp -- "$license" "$pkg/usr/share/doc/proxyfiltergui/copyright"
    # A relative link puts the command on PATH without a second copy.
    ln -s ../../opt/proxyfiltergui/proxyfilter "$pkg/usr/bin/proxyfilter"
    # What runs around install, upgrade and removal (see linux/package.sh).
    deb_script() { # name line
      { printf '#!/bin/sh\nset -e\n'; cat -- "$here/unix/linux/package.sh"; printf '%s\n' "$2"; } \
        > "$pkg/DEBIAN/$1"
    }
    deb_script preinst 'pf_stop_app'
    deb_script postinst 'if [ "$1" = configure ]; then pf_refresh_service; fi'
    deb_script prerm 'if [ "$1" = remove ]; then pf_stop_app; pf_remove_service; fi'
    cp -- "$here/unix/linux/ProxyFilterGUI.desktop" "$pkg/usr/share/applications/proxyfiltergui.desktop"
    proxyfilter_linux_icons "$root" "$pkg/usr/share/icons/hicolor" || die "icon set incomplete"
    find "$pkg" -type f -exec chmod 0644 {} +
    (cd -- "$pkg" && find opt usr -type f -print | LC_ALL=C sort | xargs md5sum) > "$pkg/DEBIAN/md5sums"
    chmod 0755 "$pkg/opt/proxyfiltergui/proxyfilter" \
      "$pkg/DEBIAN/preinst" "$pkg/DEBIAN/postinst" "$pkg/DEBIAN/prerm"
    dpkg-deb --root-owner-group --build "$pkg" "$out/$app-$version-linux-$arch.deb"

    # The same files as an RPM for Fedora, openSUSE and other RPM systems.
    rpm_arch=x86_64; [ "$arch" = arm64 ] && rpm_arch=aarch64
    rpmtop="$work/rpm-$t"
    mkdir -p -- "$rpmtop/SPECS" "$rpmtop/RPMS" "$rpmtop/BUILD" "$rpmtop/SRPMS" "$rpmtop/SOURCES"
    rpm_glibc=
    if [ -n "$glibc" ]; then rpm_glibc="Requires: glibc >= ${glibc#GLIBC_}"; fi
    fill "$here/unix/rpm/proxyfiltergui.spec" | sed -e "s|__GLIBC_REQUIRES__|$rpm_glibc|" \
      -e "/^__PACKAGE_FUNCTIONS__$/{" -e "r $here/unix/linux/package.sh" -e "d" -e "}" \
      > "$rpmtop/SPECS/proxyfiltergui.spec"
    rpmbuild --quiet -bb --target "$rpm_arch" \
      --define "_topdir $rpmtop" --define "_build_id_links none" \
      --define "pf_root $pkg" --define "__strip /bin/true" \
      --define "_binary_payload w9.gzdio" \
      "$rpmtop/SPECS/proxyfiltergui.spec" >/dev/null
    built=$(find "$rpmtop/RPMS" -name '*.rpm' -type f | head -n 1)
    [ -n "$built" ] || die "rpmbuild produced no package"
    cp -- "$built" "$out/$app-$version-linux-$arch.rpm"

    # A single-file portable copy. It uses the system's libraries like the
    # .tar.gz; the AppImage adds only the desktop entry and icon.
    if [ -n "$appimage_tool" ]; then
      appdir="$work/appimage-$t/ProxyFilterGUI.AppDir"
      mkdir -p -- "$appdir/usr/bin" "$appdir/usr/share/applications"
      cp -- "$bin" "$appdir/usr/bin/proxyfilter"
      cp -- "$guide" "$appdir/usr/bin/agent-readme.md"
      cp -- "$license" "$appdir/usr/bin/LICENSE"
      cp -- "$notices" "$appdir/usr/bin/THIRD-PARTY-NOTICES.txt"
      # Inside the image the program is found through AppRun, not /opt.
      sed -e '/^TryExec=/d' -e 's|^Exec=.*|Exec=proxyfilter|' \
        "$here/unix/linux/ProxyFilterGUI.desktop" > "$appdir/proxyfiltergui.desktop"
      cp -- "$appdir/proxyfiltergui.desktop" "$appdir/usr/share/applications/proxyfiltergui.desktop"
      icon="$root/crates/proxyfilter/resources/icons/hicolor/256x256/apps/proxyfiltergui.png"
      [ -f "$icon" ] || die "missing $icon (run scripts/render-icons.py)"
      cp -- "$icon" "$appdir/proxyfiltergui.png"
      proxyfilter_linux_icons "$root" "$appdir/usr/share/icons/hicolor" || die "icon set incomplete"
      cp -- "$icon" "$appdir/.DirIcon"
      ln -s usr/bin/proxyfilter "$appdir/AppRun"
      find "$appdir" -type f -exec chmod 0644 {} +
      chmod 0755 "$appdir/usr/bin/proxyfilter"
      appimage_arch=x86_64; [ "$arch" = arm64 ] && appimage_arch=aarch64
      # Extract-and-run needs no FUSE on the build machine.
      ARCH=$appimage_arch VERSION=$version APPIMAGE_EXTRACT_AND_RUN=1 \
        "$appimage_tool" --no-appstream --runtime-file "$appimage_runtime" \
        "$appdir" "$out/$app-$version-linux-$arch.AppImage" >/dev/null 2>"$work/appimagetool-$t.log" \
        || { cat -- "$work/appimagetool-$t.log" >&2; die "appimagetool failed for $t"; }
      chmod 0755 "$out/$app-$version-linux-$arch.AppImage"
    fi
  else
    command -v pkgbuild >/dev/null 2>&1 || die "pkgbuild not found; use --build-only"
    command -v hdiutil >/dev/null 2>&1 || die "hdiutil not found; use --build-only"
    payload="$work/$t/Applications"
    mkdir -p -- "$payload"
    make_app "$payload" "$bin"
    pkg_sign=()
    if [ -n "$installer_identity" ]; then pkg_sign=(--sign "$installer_identity"); fi
    pkgfile="$out/$app-$version-macos-$arch.pkg"
    dmgfile="$out/$app-$version-macos-$arch.dmg"
    pkgscripts="$work/pkgscripts-$t"
    mkdir -p -- "$pkgscripts"
    for script in preinstall postinstall; do
      fill "$here/unix/macos/$script" > "$pkgscripts/$script"
      chmod 0755 "$pkgscripts/$script"
    done
    pkgbuild --root "$payload" --identifier "$PF_BUNDLE_ID" \
      --component-plist "$here/unix/macos/component.plist" --scripts "$pkgscripts" \
      --version "$version" --install-location /Applications \
      ${pkg_sign[@]+"${pkg_sign[@]}"} "$pkgfile"
    # Drag-to-install disk image: the app beside a link to /Applications.
    dmgroot="$work/dmg-$t"
    mkdir -p -- "$dmgroot"
    cp -R -- "$payload/ProxyFilterGUI.app" "$dmgroot/"
    ln -s /Applications "$dmgroot/Applications"
    hdiutil create -quiet -volname "$app" -srcfolder "$dmgroot" -fs HFS+ -format UDZO \
      -ov "$dmgfile"
    if [ -n "$sign_identity" ]; then
      codesign --force --timestamp --sign "$sign_identity" "$dmgfile"
    fi
    if [ -n "$notary_profile" ]; then
      notarize "$pkgfile"
      notarize "$dmgfile"
    fi
  fi
done

printf 'Version: %s\nTargets:%s\n' "$version" "$targets"
