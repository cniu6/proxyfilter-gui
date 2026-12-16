#!/usr/bin/env bash
# Build, assemble and (optionally) sign and notarize ProxyFilter.app with its
# Network Extension. Runs on macOS with the Xcode command line tools.
#
#   ./build.sh                       unsigned bundle for a quick structure check
#   ./build.sh --sign                signed with your Developer ID and profiles
#   ./build.sh --sign --notarize     also notarized and stapled
#
# Signing needs these environment variables (see README.md):
#   PF_TEAM_ID          Apple Developer team ID, e.g. ABCDE12345
#   PF_SIGN_IDENTITY    "Developer ID Application: Your Name (ABCDE12345)"
#   PF_APP_PROFILE      Developer ID provisioning profile for the app
#   PF_EXT_PROFILE      Developer ID provisioning profile for the extension
#   PF_NOTARY_PROFILE   notarytool keychain profile (only with --notarize)
# Optional: PF_APP_ID (default com.proxyfilter.gui), PF_VERSION, PF_BUILD.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${PF_OUT:-$root/target/macos}"
app_id="${PF_APP_ID:-com.proxyfilter.gui}"
ext_id="$app_id.proxy"
team="${PF_TEAM_ID:-NOTEAM0000}"
version="${PF_VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n1)}"
build="${PF_BUILD:-1}"
sign=0
notarize=0
for arg in "$@"; do
    case "$arg" in
        --sign) sign=1 ;;
        --notarize) notarize=1 ;;
        *) echo "unknown option $arg" >&2; exit 64 ;;
    esac
done
if [[ $notarize == 1 && $sign == 0 ]]; then
    echo "--notarize needs --sign" >&2
    exit 64
fi

fill() { # template -> destination with the identifiers filled in
    sed -e "s/__APP_ID__/$app_id/g" -e "s/__EXT_ID__/$ext_id/g" -e "s/__TEAM_ID__/$team/g" \
        -e "s/__VERSION__/$version/g" -e "s/__BUILD__/$build/g" "$1" > "$2"
}

swift_build() { # name output sources...
    local name="$1" exe="$2"
    shift 2
    local parts=()
    for arch in arm64 x86_64; do
        xcrun swiftc -O -module-name "$name" -target "$arch-apple-macos11.0" \
            -framework NetworkExtension -framework SystemExtensions -framework Security \
            -o "$out/build/$name-$arch" "$@"
        parts+=("$out/build/$name-$arch")
    done
    lipo -create -output "$exe" "${parts[@]}"
}

echo "==> building the Rust GUI (universal)"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --manifest-path "$root/Cargo.toml" -p proxyfilter --target "$target"
done

app="$out/ProxyFilter.app"
rm -rf "$app" "$out/build"
mkdir -p "$out/build" "$app/Contents/MacOS" "$app/Contents/Library/SystemExtensions"
lipo -create -output "$app/Contents/MacOS/proxyfilter" \
    "$root/target/aarch64-apple-darwin/release/proxyfilter" \
    "$root/target/x86_64-apple-darwin/release/proxyfilter"

echo "==> building the launcher and the system extension"
swift_build ProxyFilterApp "$app/Contents/MacOS/ProxyFilterApp" "$here"/App/*.swift
fill "$here/App/Info.plist" "$app/Contents/Info.plist"

sysx="$app/Contents/Library/SystemExtensions/$ext_id.systemextension"
mkdir -p "$sysx/Contents/MacOS"
swift_build ProxyFilterProxy "$sysx/Contents/MacOS/$ext_id" "$here"/Extension/*.swift
fill "$here/Extension/Info.plist" "$sysx/Contents/Info.plist"

if [[ $sign == 0 ]]; then
    echo "==> unsigned bundle at $app (macOS will refuse to load the extension until it is signed)"
    exit 0
fi

: "${PF_SIGN_IDENTITY:?set PF_SIGN_IDENTITY}" "${PF_APP_PROFILE:?set PF_APP_PROFILE}" "${PF_EXT_PROFILE:?set PF_EXT_PROFILE}"
[[ $team != NOTEAM0000 ]] || { echo "set PF_TEAM_ID" >&2; exit 64; }

echo "==> signing (inside out)"
fill "$here/Extension/Extension.entitlements" "$out/build/ext.entitlements"
fill "$here/App/App.entitlements" "$out/build/app.entitlements"
cp "$PF_EXT_PROFILE" "$sysx/Contents/embedded.provisionprofile"
cp "$PF_APP_PROFILE" "$app/Contents/embedded.provisionprofile"
codesign --force --options runtime --timestamp --sign "$PF_SIGN_IDENTITY" \
    --entitlements "$out/build/ext.entitlements" "$sysx"
codesign --force --options runtime --timestamp --sign "$PF_SIGN_IDENTITY" \
    "$app/Contents/MacOS/proxyfilter"
codesign --force --options runtime --timestamp --sign "$PF_SIGN_IDENTITY" \
    --entitlements "$out/build/app.entitlements" "$app"
codesign --verify --deep --strict --verbose=2 "$app"

if [[ $notarize == 1 ]]; then
    : "${PF_NOTARY_PROFILE:?set PF_NOTARY_PROFILE}"
    echo "==> notarizing"
    ditto -c -k --keepParent "$app" "$out/ProxyFilter.zip"
    xcrun notarytool submit "$out/ProxyFilter.zip" --keychain-profile "$PF_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    spctl --assess --type execute --verbose "$app"
fi
echo "==> done: $app (copy it to /Applications before first use)"
