# Single source of truth for the macOS identifiers.
#
# Sourced by installer/build-unix.sh and macos/NetworkExtension/build.sh, and
# read as plain KEY=value lines by scripts/check-build-metadata.py and a unit
# test in the application, so the installer, the Network Extension build and the
# sign-in LaunchAgent can never drift apart again.
PF_BUNDLE_ID=com.proxyfiltergui.desktop
PF_EXTENSION_ID=com.proxyfiltergui.desktop.proxy
PF_LAUNCH_AGENT_LABEL=com.proxyfiltergui.desktop
PF_LEGACY_LAUNCH_AGENT_LABEL=com.proxyfiltergui.app
PF_APP_BUNDLE_NAME=ProxyFilterGUI.app
