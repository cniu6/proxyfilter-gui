# Generate the application icon (.icns) from the product's vector artwork.
#
# crates/proxyfilter/resources/logo.svg is the source. If an SVG renderer
# (rsvg-convert or resvg) is installed it is rendered fresh at 1024 px;
# otherwise the committed 1024 px master, produced from the same SVG by
# scripts/render-icons.py, is used. sips and iconutil ship with macOS.
proxyfilter_icon_master() { # repo-root work-dir -> prints the master PNG path
    local root=$1 work=$2 svg out
    svg="$root/crates/proxyfilter/resources/logo.svg"
    out="$work/logo-master-1024.png"
    if command -v rsvg-convert >/dev/null 2>&1 \
        && rsvg-convert -w 1024 -h 1024 "$svg" -o "$out" >/dev/null 2>&1; then
        printf '%s\n' "$out"
    elif command -v resvg >/dev/null 2>&1 \
        && resvg -w 1024 -h 1024 "$svg" "$out" >/dev/null 2>&1; then
        printf '%s\n' "$out"
    else
        printf '%s\n' "$root/crates/proxyfilter/resources/icons/logo-1024.png"
    fi
}

proxyfilter_icon() {
    local root=$1 work=$2 bundle=$3 size doubled master iconset
    master=$(proxyfilter_icon_master "$root" "$work")
    [ -f "$master" ] || { echo "missing icon master $master (run scripts/render-icons.py)" >&2; return 1; }
    iconset=$(mktemp -d "$work/icon.XXXXXX")/ProxyFilterGUI.iconset
    mkdir -p "$iconset" "$bundle/Contents/Resources"
    for size in 16 32 128 256 512; do
        doubled=$((size * 2))
        sips -z "$size" "$size" "$master" --out "$iconset/icon_${size}x${size}.png" >/dev/null
        sips -z "$doubled" "$doubled" "$master" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns -o "$bundle/Contents/Resources/ProxyFilterGUI.icns" "$iconset"
}
