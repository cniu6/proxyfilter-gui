# Linux icon theme sizes. Sourced by installer/build-unix.sh.
#
# The PNGs are rendered from crates/proxyfilter/resources/logo.svg by
# scripts/render-icons.py; the scalable SVG is the vector file itself, so a
# desktop that can use vector art always gets the sharpest result.
PF_ICON_SIZES="16 24 32 48 64 128 256 512"

# Copy the hicolor theme tree (every raster size plus the scalable SVG) into $2,
# which becomes <prefix>/share/icons/hicolor.
proxyfilter_linux_icons() { # repo-root destination
  local res="$1/crates/proxyfilter/resources" dest="$2" size
  for size in $PF_ICON_SIZES; do
    local png="$res/icons/hicolor/${size}x${size}/apps/proxyfiltergui.png"
    [ -f "$png" ] || { printf 'missing icon %s (run scripts/render-icons.py)\n' "$png" >&2; return 1; }
    mkdir -p -- "$dest/${size}x${size}/apps"
    cp -- "$png" "$dest/${size}x${size}/apps/proxyfiltergui.png"
  done
  mkdir -p -- "$dest/scalable/apps"
  cp -- "$res/logo.svg" "$dest/scalable/apps/proxyfiltergui.svg"
}
