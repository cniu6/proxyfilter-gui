"""网页上的文档不提界面的参考项目。只改发布目录里的副本，仓库里的原文不动。

用法: python3 site/tools/clean-docs.py <发布目录>/docs
"""
import pathlib
import re
import sys

RULES = [
    # README 各语言的“参考与许可”那一句：只留引擎参考。
    (r'(ProxyBridge\]\([^)]*\))[^\[\n]*\[Argus\]\([^)]*\)', r'\1'),
    (r'其余照 Argus，从上到下四层，逐项对照见 \[Argus 界面对照表\]\([^)]*\)：', '其余从上到下四层：'),
    (r'一套 Argus 式表格', '一套表格'),
    (r'照 Argus 的做法，', ''),
    (r'Argus 的同类做法与剩余项见\[界面风格研究\]\([^)]*\)', ''),
    (r'改了什么(、哪些没做)?见 \[Argus 界面对照表\]\([^)]*\)。', ''),
    (r'分支 `claude/argus-[\w-]+`，', ''),
    (r'改为 Argus 式', '改为'),
    (r'对照 Argus 改界面', '界面调整'),
    (r'与 Argus 视觉', '与视觉'),
    (r'与-argus-视觉', '与视觉'),
]

for path in pathlib.Path(sys.argv[1]).rglob('*.md'):
    text = path.read_text(encoding='utf-8')
    new = text
    if path.name == 'INDEX.md':
        new = ''.join(line for line in new.splitlines(keepends=True) if 'argus' not in line.lower())
    for pattern, replacement in RULES:
        new = re.sub(pattern, replacement, new)
    if new != text:
        path.write_text(new, encoding='utf-8')
    for number, line in enumerate(new.splitlines(), 1):
        if 'argus' in line.lower():
            print(f'提醒：{path.name}:{number} 还提到参考项目', file=sys.stderr)
