#!/usr/bin/env bash
# Build, assemble and (optionally) sign and notarize ProxyFilterGUI.app with its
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
# Optional: PF_APP_ID (default: PF_BUNDLE_ID from installer/unix/identifiers.sh), PF_VERSION, PF_BUILD.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${PF_OUT:-$root/target/macos}"
source "$root/installer/unix/identifiers.sh"
app_id="${PF_APP_ID:-$PF_BUNDLE_ID}"
ext_id="$app_id.proxy"
team="${PF_TEAM_ID:-NOTEAM0000}"
source "$root/installer/unix/version.sh"
if [ -n "${PF_VERSION:-}" ]; then proxyfilter_versions "$root/Cargo.toml" "$PF_VERSION"; else proxyfilter_versions "$root/Cargo.toml"; fi
version=$PF_DISPLAY_VERSION
build=${PF_BUILD:-$PF_NUMERIC_VERSION}
[[ "$build" =~ ^[0-9]+(\.[0-9]+){0,2}$ ]] || { printf 'Invalid PF_BUILD\n' >&2; exit 64; }
[[ "$app_id" =~ ^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$ && "$team" =~ ^[A-Z0-9]{10}$ ]] || { printf 'Invalid app or team identifier\n' >&2; exit 64; }
check_only=0
sign=0
notarize=0
for arg in "$@"; do
    case "$arg" in
        --check) check_only=1 ;;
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

swift_compile() { # arch module mode [sources...]
    local arch="$1" module="$2" mode="$3"
    shift 3
    local args=(-swift-version 5 -sdk "$(xcrun --sdk macosx --show-sdk-path)"
                -module-name "$module" -target "$arch-apple-macos11.0"
                -framework NetworkExtension -framework SystemExtensions -framework Security)
    # --check and the real build share these flags; only the mode differs.
    if [ "$mode" = typecheck ]; then
        xcrun swiftc -typecheck "${args[@]}" "$@"
    else
        xcrun swiftc -O "${args[@]}" -o "$out/build/$module-$arch" "$@"
    fi
}

swift_build() { # name output sources...
    local name="$1" exe="$2"
    shift 2
    local parts=()
    for arch in arm64 x86_64; do
        swift_compile "$arch" "$name" O "$@"
        parts+=("$out/build/$name-$arch")
    done
    lipo -create -output "$exe" "${parts[@]}"
}

if [ "$check_only" = 1 ]; then
    [[ $sign = 0 && $notarize = 0 ]] || { printf 'Cannot sign in check mode\n' >&2; exit 64; }
    for arch in arm64 x86_64; do
        swift_compile "$arch" ProxyFilterApp typecheck "$here"/App/*.swift
        swift_compile "$arch" ProxyFilterProxy typecheck "$here"/Extension/*.swift
    done
    # Test the native encoder and parser without loading or installing the provider.
    out=$(mktemp -d "${TMPDIR:-/tmp}/proxyfilter-swift.XXXXXX")
    trap 'rm -rf -- "$out"' EXIT
    mkdir "$out/build"
    arch=$(uname -m)
    swift_compile "$arch" WireTests O "$here/Extension/Wire.swift" "$here/Tests/main.swift"
    "$out/build/WireTests-$arch"
    exit 0
fi
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
target_dir=${CARGO_TARGET_DIR:-$root/target}
echo "==> building the Rust GUI (universal)"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked --release --manifest-path "$root/Cargo.toml" --target-dir "$target_dir" -p proxyfilter --bin proxyfilter --target "$target"
done

mkdir -p "$out"
out=$(cd "$out" && pwd -P)
case "$out" in /|"$root"|"${HOME:-}") printf 'Unsafe output directory\n' >&2; exit 64 ;; esac
app="$out/$PF_APP_BUNDLE_NAME"
if [[ -e "$app" || -L "$app" ]]; then
    printf 'Output exists. Choose a new PF_OUT directory to keep the previous app.\n' >&2
    exit 64
fi
mkdir -p "$out/build" "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/Library/SystemExtensions"
lipo -create -output "$app/Contents/MacOS/proxyfilter" \
    "$target_dir/aarch64-apple-darwin/release/proxyfilter" \
    "$target_dir/x86_64-apple-darwin/release/proxyfilter"

cp "$root/agent-readme.md" "$root/LICENSE" "$app/Contents/Resources/"
source "$root/installer/unix/macos/icon.sh"
proxyfilter_icon "$root" "$out/build" "$app"
echo "==> building the launcher and the system extension"
swift_build ProxyFilterApp "$app/Contents/MacOS/ProxyFilterApp" "$here"/App/*.swift
fill "$here/App/Info.plist" "$app/Contents/Info.plist"

sysx="$app/Contents/Library/SystemExtensions/$ext_id.systemextension"
mkdir -p "$sysx/Contents/MacOS"
swift_build ProxyFilterProxy "$sysx/Contents/MacOS/$ext_id" "$here"/Extension/*.swift
fill "$here/Extension/Info.plist" "$sysx/Contents/Info.plist"

plutil -lint "$app/Contents/Info.plist" "$sysx/Contents/Info.plist"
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
    ditto -c -k --keepParent "$app" "$out/ProxyFilterGUI.zip"
    xcrun notarytool submit "$out/ProxyFilterGUI.zip" --keychain-profile "$PF_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    spctl --assess --type execute --verbose "$app"
fi
echo "==> done: $app (copy it to /Applications before first use)"
