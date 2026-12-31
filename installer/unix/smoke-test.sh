#!/usr/bin/env bash
# Isolated smoke test for installer/build-unix.sh. Bash 3.2 compatible.
# Uses private temp dirs and tiny synthetic binaries; never runs proxyfilter,
# installs packages, changes system settings or invokes cargo.
set -eu

here=$(cd -- "$(dirname -- "$0")" && pwd)
script="$here/../build-unix.sh"
repo=$(cd -- "$here/../.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/proxyfilter-smoke.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT HUP INT TERM

pass=0
ok() { pass=$((pass + 1)); printf 'ok - %s\n' "$*"; }
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
assert_file() { [ -f "$1" ] || fail "missing file: $1"; }

for tool in bash tar sed grep cmp file python3 dpkg-deb readelf rpmbuild rpm zip unzip; do
  command -v "$tool" >/dev/null 2>&1 || fail "missing tool: $tool"
done

source "$here/version.sh"
proxyfilter_versions "$repo/Cargo.toml"
version=$PF_DISPLAY_VERSION
case "$version" in ''|v*|*/*|*..*) fail "bad version from Cargo.toml" ;; esac

bin="$tmp/bin"; out="$tmp/out"; mkdir -p -- "$bin" "$out"
python3 -I - "$bin" <<'PY'
import os, struct, sys
b = sys.argv[1]
# Minimal but valid ELF/Mach-O headers so `file -b` identifies the architecture.
for d in ("linux-x64", "linux-arm64"):
    os.makedirs(os.path.join(b, d), exist_ok=True)
    e_ident = b"\x7fELF\x02\x01\x01\x00" + b"\x00" * 8
    # e_type=ET_EXEC, e_machine=62 (x86-64) or 183 (aarch64), e_version=1
    machine = 62 if d.endswith("x64") else 183
    ehdr = e_ident + struct.pack("<HHIQQQIHHHHHH", 2, machine, 1, 0, 0, 0, 0, 64, 0, 0, 0, 0, 0)
    open(os.path.join(b, d, "proxyfilter"), "wb").write(ehdr)
for d, cpu in (("macos-x64", 0x01000007), ("macos-arm64", 0x0100000c)):
    os.makedirs(os.path.join(b, d), exist_ok=True)
    mh = struct.pack("<IiiIIIII", 0xfeedfacf, cpu, 3, 2, 0, 0, 0, 0)
    open(os.path.join(b, d, "proxyfilter"), "wb").write(mh)
PY

targets="linux-x64 linux-arm64 macos-x64 macos-arm64"
args=
for t in $targets; do args="$args --target $t"; done
# shellcheck disable=SC2086
bash "$script" $args --binary-dir "$bin" --out "$out" --build-only >/dev/null

for t in $targets; do
  case "$t" in linux-*) os=linux ;; macos-*) os=macos ;; esac
  arch=${t##*-}
  base="ProxyFilterGUI-$version-$os-$arch-portable"
  assert_file "$out/$base"
  cmp -s "$out/$base" "$bin/$t/proxyfilter" || fail "$base raw asset differs"
  extract="$tmp/extract-$t"; mkdir -p -- "$extract"
  if [ "$os" = linux ]; then
    assert_file "$out/$base.tar.gz"
    listing=$(tar -tzf "$out/$base.tar.gz" | grep -v '/$' | LC_ALL=C sort)
    folder=${base%-portable}
    expected=$(printf '%s\n' "$folder/LICENSE" "$folder/THIRD-PARTY-NOTICES.txt" \
      "$folder/agent-readme.md" "$folder/proxyfilter" | LC_ALL=C sort)
    [ "$listing" = "$expected" ] || fail "$base archive contents: $listing"
    tar -xzf "$out/$base.tar.gz" -C "$extract"
    dir="$extract/$folder"
    docs_dir="$dir"
  else
    # The macOS portable build is the app bundle itself, zipped.
    # Contents/MacOS holds only executable Mach-O code so Apple codesign succeeds.
    assert_file "$out/$base.zip"
    [ ! -e "$out/$base.tar.gz" ] || fail "$base still writes a bare tarball"
    (cd -- "$extract" && unzip -q "$out/$base.zip")
    dir="$extract/ProxyFilterGUI.app/Contents/MacOS"
    docs_dir="$extract/ProxyFilterGUI.app/Contents/Resources"
    [ -x "$dir/proxyfilter" ] || fail "$base app binary is not executable"
    [ ! -e "$dir/agent-readme.md" ] && [ ! -e "$dir/LICENSE" ] || fail "$base non-code files in Contents/MacOS"
    grep -q "<string>$version</string>" "$extract/ProxyFilterGUI.app/Contents/Info.plist" || fail "$base Info.plist version"
  fi
  cmp -s "$dir/proxyfilter" "$bin/$t/proxyfilter" || fail "$base binary differs"
  cmp -s "$docs_dir/agent-readme.md" "$repo/agent-readme.md" || fail "$base guide differs"
  cmp -s "$docs_dir/LICENSE" "$repo/LICENSE" || fail "$base license differs"
  cmp -s "$docs_dir/THIRD-PARTY-NOTICES.txt" "$repo/THIRD-PARTY-NOTICES.txt" || fail "$base notices differ"
  ok "$t portable build and raw asset"
done

# Reject malformed versions and path traversal before any output is written.
for bad in v1.2.3 ../escape '1 2' 'a/b' '' '..'; do
  badout="$tmp/bad-$(printf '%s' "$bad" | tr -c 'A-Za-z0-9' '_')"
  mkdir -p -- "$badout"
  if bash "$script" --target linux-x64 --binary-dir "$bin" --out "$badout" \
      --version "$bad" --build-only >/dev/null 2>&1; then
    fail "accepted invalid --version: $bad"
  fi
done
ok "invalid versions are rejected"

if bash "$script" --target linux-x64 --binary-dir "$tmp/none" --out "$tmp/nope" \
    --build-only >/dev/null 2>&1; then fail "accepted missing --binary-dir"; fi
ok "missing binary directory is rejected"

# Architecture mismatch must fail rather than packaging a wrong binary.
mismatch="$tmp/mismatch"; mkdir -p -- "$mismatch/linux-arm64"
cp -- "$bin/linux-x64/proxyfilter" "$mismatch/linux-arm64/proxyfilter"
if bash "$script" --target linux-arm64 --binary-dir "$mismatch" --out "$out" \
    --build-only >/dev/null 2>&1; then fail "accepted architecture mismatch"; fi
if bash "$script" --target linux-arm64 --binary-dir "$bin" --out "$tmp/bad-rt" \
    --appimage-tool "$bin/linux-x64/proxyfilter" --appimage-runtime "$bin/linux-x64/proxyfilter" >/dev/null 2>&1; then
  fail "accepted mismatched --appimage-runtime architecture"
fi
ok "architecture mismatch is rejected"

# Real dpkg-deb packaging of a small fixture, no installation.
linux_out="$tmp/deb-out"; mkdir -p -- "$linux_out"
bash "$script" --target linux-x64 --binary-dir "$bin" --out "$linux_out" >/dev/null
deb="$linux_out/ProxyFilterGUI-$version-linux-x64.deb"
assert_file "$deb"
dpkg-deb -I "$deb" > "$tmp/deb-info"
grep -q '^ Architecture: amd64$' "$tmp/deb-info" || fail "wrong .deb architecture"
grep -q '^ Depends: libc6' "$tmp/deb-info" || fail "missing runtime dependency"
dpkg-deb -c "$deb" > "$tmp/deb-list"
grep -q './opt/proxyfiltergui/proxyfilter$' "$tmp/deb-list" || fail "missing installed binary"
grep -q './opt/proxyfiltergui/agent-readme.md$' "$tmp/deb-list" || fail "missing agent guide"
grep -q './opt/proxyfiltergui/LICENSE$' "$tmp/deb-list" || fail "missing license"
grep -q './opt/proxyfiltergui/THIRD-PARTY-NOTICES.txt$' "$tmp/deb-list" || fail "missing notices"
grep -q './usr/bin/proxyfilter -> ../../opt/proxyfiltergui/proxyfilter$' "$tmp/deb-list" || fail "missing command link"
grep -q './usr/share/applications/proxyfiltergui.desktop$' "$tmp/deb-list" || fail "missing desktop entry"
for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512; do
  grep -q "./usr/share/icons/hicolor/$size/apps/proxyfiltergui.png\$" "$tmp/deb-list" || fail "missing $size icon"
done
grep -q './usr/share/icons/hicolor/scalable/apps/proxyfiltergui.svg$' "$tmp/deb-list" || fail "missing scalable icon"
ok "real dpkg-deb package layout and metadata"

# The RPM carries the same files, no scripts and the right architecture.
rpmfile="$linux_out/ProxyFilterGUI-$version-linux-x64.rpm"
assert_file "$rpmfile"
[ "$(rpm -qp --qf '%{ARCH}' "$rpmfile" 2>/dev/null)" = x86_64 ] || fail "wrong .rpm architecture"
rpm -qlp "$rpmfile" 2>/dev/null > "$tmp/rpm-list"
for f in /opt/proxyfiltergui/proxyfilter /opt/proxyfiltergui/agent-readme.md /opt/proxyfiltergui/LICENSE /usr/bin/proxyfilter \
         /opt/proxyfiltergui/THIRD-PARTY-NOTICES.txt \
         /usr/share/applications/proxyfiltergui.desktop; do
  grep -qx "$f" "$tmp/rpm-list" || fail "rpm misses $f"
done
ok "real rpmbuild package layout and metadata"

# Both packages close the program and look after its service, and nothing else.
rpm -qp --scripts "$rpmfile" 2>/dev/null > "$tmp/rpm-scripts"
dpkg-deb -e "$deb" "$tmp/deb-control"
for script in preinst postinst prerm; do
  [ -x "$tmp/deb-control/$script" ] || fail ".deb misses $script"
  sh -n "$tmp/deb-control/$script" || fail "$script does not parse"
done
for scripts in "$tmp/rpm-scripts" "$tmp/deb-control/preinst"; do
  grep -q '^pf_stop_app() {' "$scripts" || fail "scripts do not close the program"
  if grep -qE 'HOME|\.local|/home/|rm -r' "$scripts"; then fail "a package script touches user data"; fi
done
grep -q -- '--refresh-boot-service' "$tmp/rpm-scripts" || fail "rpm does not update the service"
grep -q -- '--refresh-boot-service' "$tmp/deb-control/postinst" || fail ".deb does not update the service"
if grep -q '__PACKAGE_FUNCTIONS__' "$tmp/rpm-scripts"; then fail "rpm scripts were not filled in"; fi
ok "package scripts"

# The AppImage needs the pinned tools from fetch-appimage-tools.sh. Without
# PF_APPIMAGETOOL and PF_APPIMAGE_RUNTIME this check only confirms the two
# inputs are required together.
if bash "$script" --target linux-x64 --binary-dir "$bin" --out "$tmp/half" \
    --appimage-tool "$script" >/dev/null 2>&1; then fail "accepted one AppImage input"; fi
if [ -n "${PF_APPIMAGETOOL:-}" ] && [ -n "${PF_APPIMAGE_RUNTIME:-}" ]; then
  image_out="$tmp/appimage-out"; mkdir -p -- "$image_out"
  bash "$script" --target linux-x64 --binary-dir "$bin" --out "$image_out" \
    --appimage-tool "$PF_APPIMAGETOOL" --appimage-runtime "$PF_APPIMAGE_RUNTIME" >/dev/null
  image="$image_out/ProxyFilterGUI-$version-linux-x64.AppImage"
  [ -x "$image" ] || fail "missing executable AppImage"
  (cd -- "$tmp" && "$image" --appimage-extract >/dev/null) || fail "AppImage does not extract"
  for f in AppRun proxyfiltergui.desktop proxyfiltergui.png usr/bin/proxyfilter \
           usr/bin/agent-readme.md usr/bin/LICENSE \
           usr/bin/THIRD-PARTY-NOTICES.txt; do
    [ -e "$tmp/squashfs-root/$f" ] || fail "AppImage misses $f"
  done
  cmp -s "$tmp/squashfs-root/usr/bin/proxyfilter" "$bin/linux-x64/proxyfilter" || fail "AppImage binary differs"
  grep -qx 'Exec=proxyfilter' "$tmp/squashfs-root/proxyfiltergui.desktop" || fail "AppImage desktop Exec"
  ok "AppImage layout and inputs"
else
  ok "AppImage inputs are required together (AppImage build skipped: no PF_APPIMAGETOOL)"
fi

# Templates and guide remain present; no maintainer/postinstall scripts.
for f in "$here/debian/control" "$here/linux/ProxyFilterGUI.desktop" \
         "$here/macos/Info.plist" "$repo/docs/UNIX_PACKAGING.md"; do
  assert_file "$f"
done
grep -q '/opt/proxyfiltergui/proxyfilter' "$here/linux/ProxyFilterGUI.desktop" || fail "wrong desktop Exec"
grep -q '__APP_ID__' "$here/macos/Info.plist" || fail "bundle id is not templated"
grep -q '^PF_BUNDLE_ID=com.proxyfiltergui.desktop$' "$here/identifiers.sh" || fail "missing bundle id"
ok "minimal templates and guide present"

printf 'PASS: %d smoke checks\n' "$pass"
