#!/usr/bin/env python3
"""把应用的 14 种界面文字转成网页用的脚本：python3 app-strings.py <仓库根目录> <输出目录>

演示里的按钮、标题和提示直接用应用自己的译文，应用改了字，网页跟着改。
"""
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
out = pathlib.Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
locales_dir = root / 'crates' / 'proxyfilter' / 'locales'
folders = sorted(p for p in locales_dir.iterdir() if p.is_dir())
if not folders:
    raise SystemExit(f'no locale directories found under {locales_dir}')
for folder in folders:
    name = folder.name
    lang = {'ja-JP': 'ja'}.get(name, name)
    table = {}
    for path in sorted(folder.glob('*.json')):
        space = path.stem
        data = json.loads(path.read_text(encoding='utf-8'))
        for key, value in data.items():
            if isinstance(value, str):
                table[f'{space}.{key}'] = value
    body = json.dumps(table, ensure_ascii=False, separators=(',', ':')).replace('</', '<\\/')
    (out / f'app-{lang}.js').write_text(
        f'(window.PFApp = window.PFApp || {{}})[{json.dumps(lang)}] = {body};\n',
        encoding='utf-8',
    )
