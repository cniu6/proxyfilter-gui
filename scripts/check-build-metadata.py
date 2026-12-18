"""Verify product versions and platform metadata without building any archives."""

import argparse
import json
import plistlib
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def text(name):
    return (ROOT / name).read_text(encoding="utf-8-sig")


def versions():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--offline", "--locked", "--format-version", "1"],
        cwd=ROOT,
    ))
    label = metadata["metadata"]["proxyfilter"]["display-version"]
    require(re.fullmatch(r"0\.[0-9]{2}|(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", label),
            "invalid display-version")
    canonical = "0.0." + str(int(label[2:])) if label.count(".") == 1 else label
    for package in metadata["packages"]:
        require(package["version"] == canonical, f"{package['name']} version mismatch")
        block = f'name = "{package["name"]}"\nversion = "{canonical}"'
        require(block in text("Cargo.lock"), f"{package['name']} lockfile version mismatch")
    # Keep the build script, installer and checker on the same display label.
    build = text("crates/proxyfilter/build.rs")
    require("PF_DISPLAY_VERSION" in build and "display-version" in build,
            "build script does not publish the display version")
    power = text("installer/build.ps1")
    require("[switch]$CheckOnly" in power and "display-version" in power,
            "installer cannot check the display version")
    return label, canonical


def check_apple(label, numeric):
    values = {"__VERSION__": label, "__BUILD__": numeric, "__TEAM_ID__": "TESTTEAM01",
              "__APP_ID__": "com.proxyfilter.gui", "__EXT_ID__": "com.proxyfilter.gui.proxy"}
    templates = ["installer/unix/macos/Info.plist", "macos/NetworkExtension/App/Info.plist",
                 "macos/NetworkExtension/Extension/Info.plist", "macos/NetworkExtension/App/App.entitlements",
                 "macos/NetworkExtension/Extension/Extension.entitlements"]
    for name in templates:
        source = text(name)
        for key, value in values.items():
            source = source.replace(key, value)
        require(not re.search(r"__[A-Z_]+__", source), f"{name} contains an unfilled variable")
        info = plistlib.loads(source.encode())
        if name.endswith(".entitlements"):
            capability = "com.apple.developer.networking.networkextension"
            require(info.get(capability) == ["app-proxy-provider-systemextension"],
                    f"{name} missing Network Extension capability")
            is_app = name.endswith("App.entitlements")
            bundle = values["__APP_ID__" if is_app else "__EXT_ID__"]
            require(info.get("com.apple.application-identifier") == values["__TEAM_ID__"] + "." + bundle,
                    f"{name} application identifier mismatch")
            if is_app:
                require(info.get("com.apple.developer.system-extension.install") is True,
                        "missing system extension installation entitlement")
            continue
        require(info["CFBundleShortVersionString"] == label, f"{name} marketing version mismatch")
        require(info["CFBundleVersion"] == numeric, f"{name} build number mismatch")
        require(info["CFBundleExecutable"] and info["CFBundleIdentifier"], f"{name} invalid bundle")
        if info["CFBundlePackageType"] == "APPL":
            require(info.get("NSLocationUsageDescription"), f"{name} missing Wi-Fi privacy description")
            require(info.get("CFBundleIconFile") == "ProxyFilterGUI.icns", f"{name} incorrect icon")
        if info["CFBundleExecutable"] == "ProxyFilterApp":
            require(info.get("PFExtensionIdentifier") == values["__EXT_ID__"], "launcher extension ID mismatch")
        if info["CFBundlePackageType"] == "SYSX":
            require(info["CFBundleExecutable"] == info["CFBundleIdentifier"] == values["__EXT_ID__"],
                    "extension executable mismatch")
            require(info["NetworkExtension"]["NEProviderClasses"]["com.apple.networkextension.app-proxy"]
                    == "TransparentProxyProvider", "incorrect app proxy provider class")
        if name.startswith("macos/NetworkExtension/"):
            require(info.get("NSSystemExtensionUsageDescription"), f"{name} missing extension description")
        for key in ["NSLocationUsageDescription", "NSSystemExtensionUsageDescription"]:
            if key in info:
                require(re.search(r"[一-鿿]", info[key]) and re.search(r"[a-zA-Z]{3,}", info[key]),
                        f"{name} lacks a bilingual {key}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="Also check a locally built executable")
    args = parser.parse_args()
    display, numeric = versions()
    check_apple(display, numeric)
    require(re.search(r"(?m)^DriverVer\s*=\s*[^,]+,\s*" + re.escape(numeric) + r"\.0\s*$", text("windows/wfp-redirect/proxyfilter_redirect.inf")),
            "Windows driver version mismatch")
    nsis = text("installer/ProxyFilterGUI.nsi")
    require('VIProductVersion "${NUMERIC_VERSION}.0"' in nsis, "invalid NSIS file version")
    require('"DisplayVersion" "${VERSION}"' in nsis, "invalid NSIS display version")
    require('Version: __VERSION__' in text('installer/unix/debian/control'), 'missing Debian version')
    if args.binary:
        binary = args.binary.resolve(strict=True)
        for flag in ("-V", "--version"):
            version = subprocess.check_output([str(binary), flag], timeout=15).decode().strip()
            require(version == f"ProxyFilterGUI {display}", f"{flag} version mismatch")
        help_output = subprocess.check_output([str(binary), "--help"], timeout=15).decode()
        require(display in help_output and "--version" in help_output, "missing version in help")
    print(f"Verified product version {display} (Cargo {numeric}) and platform metadata")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.SubprocessError) as failure:
        print(f"Build metadata check failed: {failure}", file=sys.stderr)
        sys.exit(1)
