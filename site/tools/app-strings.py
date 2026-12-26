#!/usr/bin/env python3
"""把应用的 14 种界面文字转成网页用的脚本：python3 app-strings.py <仓库根目录> <输出目录>

演示里的按钮、标题和提示直接用应用自己的译文，应用改了字，网页跟着改。
"""
import glob
import json
import os
import sys

root, out = sys.argv[1], sys.argv[2]
os.makedirs(out, exist_ok=True)
for folder in sorted(glob.glob(os.path.join(root, 'crates/proxyfilter/locales/*'))):
    name = os.path.basename(folder)
    lang = {'ja-JP': 'ja'}.get(name, name)
    table = {}
    for path in sorted(glob.glob(os.path.join(folder, '*.json'))):
        space = os.path.basename(path)[:-5]
        with open(path, encoding='utf-8') as f:
            for key, value in json.load(f).items():
                if isinstance(value, str):
                    table[f'{space}.{key}'] = value
    with open(os.path.join(out, f'app-{lang}.js'), 'w', encoding='utf-8') as f:
        body = json.dumps(table, ensure_ascii=False, separators=(',', ':'))
        f.write(f'(window.PFApp = window.PFApp || {{}})[{json.dumps(lang)}] = {body};\n')
