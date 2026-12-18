#!/usr/bin/env bash
# Inspect the shared build inputs offline. The native --check job type-checks
# both architectures and exercises the actual encoder and parser on macOS.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
ne="$root/macos/NetworkExtension"
bash -n "$ne/build.sh"
python3 -I "$root/scripts/check-build-metadata.py"
python3 -I - "$root" <<'PY'
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
app = root / 'macos/NetworkExtension'
engine = root / 'crates/proxyfilter-engine/src/redirect/ne'
helper = (app / 'App/ProxyControl.swift').read_text(encoding='utf8')
control = (engine / 'control.rs').read_text(encoding='utf8')
wire = (app / 'Extension/Wire.swift').read_text(encoding='utf8')
protocol = (engine / 'wire.rs').read_text(encoding='utf8')


def number(pattern, text):
    found = re.search(pattern, text)
    if not found:
        sys.exit(f'Missing protocol constant matching {pattern}')
    return int(found[1])


approval = number(r'\.now\(\) \+ (\d+)', helper)
for action, status in [('start', 'connected'), ('stop', 'disconnected')]:
    timeout = number(rf'command\("{action}", [^,]+, (\d+)\)', control)
    wait = number(rf'until: \.{status}, seconds: (\d+)', helper)
    if timeout <= wait + (approval if action == 'start' else 0):
        sys.exit(f'Insufficient launcher timeout for {action}')
for name in ['TCP', 'UDP']:
    if number(rf'KIND_{name}: u8 = (\d+)', protocol) != number(rf'kind{name}: UInt8 = (\d+)', wire):
        sys.exit(f'Inconsistent {name} frame type')
if number(r'TOKEN_LEN: usize = (\d+)', protocol) * 2 != number(r'hex\.utf8\.count == (\d+)', wire):
    sys.exit('Inconsistent bridge token length')
if number(r'MAX_PATH: usize = (\d+)', protocol) != number(r'path\.utf8\.count <= (\d+)', wire):
    sys.exit('Inconsistent bridge path limit')
print('Verified macOS extension metadata, protocol constants and deadlines (offline)')
PY
