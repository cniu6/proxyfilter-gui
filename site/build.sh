#!/usr/bin/env bash
# 拼出可发布的网页目录：bash site/build.sh <输出目录>
# 图标和实拍图直接取仓库里现有的文件，不另存一份。
set -euo pipefail
out=${1:?用法: bash site/build.sh <输出目录>}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out/assets" "$out/shots/platforms" "$out/i18n"
cp -r "$root/site/index.html" "$root/site/docs.html" "$root/site/css" "$root/site/js" "$out/"
cp "$root/crates/proxyfilter/resources/icons/logo-128.png" "$out/assets/logo.png"
for page in overview rules connections proxies ports engines protection settings; do
  cp "$root/docs/screenshots/$page-light.png" "$root/docs/screenshots/$page-dark.png" "$out/shots/"
done
for shot in macos-overview macos-tray linux-wayland-gnome linux-kde-tray; do
  cp "$root/docs/screenshots/platforms/$shot.png" "$out/shots/platforms/"
done
# 文档页读的是仓库里的原文。
mkdir -p "$out/docs/readme"
cp "$root"/docs/*.md "$out/docs/"
cp "$root"/docs/readme/README.*.md "$out/docs/readme/"
cp "$root/README.md" "$out/docs/readme/README.zh-CN.md"
cp "$root/agent-readme.md" "$out/docs/"
py=$(command -v python3 || command -v python)
"$py" "$root/site/tools/clean-docs.py" "$out/docs"

# 多语言：应用的界面文字现场生成，网页自己的译文直接拷。
"$py" "$root/site/tools/app-strings.py" "$root" "$out/i18n"
cp "$root"/site/i18n/*.js "$out/i18n/"
