# Generate the application icon from the product artwork using macOS tools.
proxyfilter_icon() {
    local root=$1 work=$2 bundle=$3 size doubled src iconset
    iconset=$(mktemp -d "$work/icon.XXXXXX")/ProxyFilterGUI.iconset
    mkdir -p "$iconset" "$bundle/Contents/Resources"
    for size in 16 32 128 256 512; do
        doubled=$((size * 2))
        src="$root/crates/proxyfilter/resources/icons/logo-128.png"
        if [ "$size" -le 32 ]; then src="$root/crates/proxyfilter/resources/icons/logo-32.png"; fi
        sips -z "$size" "$size" "$src" --out "$iconset/icon_${size}x${size}.png" >/dev/null
        sips -z "$doubled" "$doubled" "$src" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns -o "$bundle/Contents/Resources/ProxyFilterGUI.icns" "$iconset"
}
