#!/usr/bin/env bash
# Fail when a Windows binary imports a DLL or function that Windows 7 SP1 lacks.
# Usage: check-win7-imports.sh <objdump> <file.exe>
# A static check of the import table only; it does not prove the program works.
set -euo pipefail
objdump=$1
exe=$2
imports=$("$objdump" -p "$exe" | awk '/DLL Name:/ { dll = tolower($3); next }
    /^\t[0-9a-f]+\t/ && dll { print dll, $NF }')
[ -n "$imports" ] || { echo "no import table read from $exe" >&2; exit 1; }

# Only these system DLLs; api-ms-*, bcryptprimitives, combase, dcomp, shcore and
# icuuc are all newer than Windows 7.
allowed='advapi32|bcrypt|crypt32|fwpuclnt|iphlpapi|kernel32|msvcrt|ntdll|ole32|oleaut32|psapi|shell32|user32|wininet|wlanapi|ws2_32'
bad_dll=$(printf '%s\n' "$imports" | awk '{print $1}' | sort -u | grep -Ev "^($allowed)\.dll$" || true)
# Newer functions that live in DLLs Windows 7 does have.
newer='WaitOnAddress|WakeByAddressAll|WakeByAddressSingle|GetSystemTimePreciseAsFileTime|ProcessPrng|GetDpiForWindow|GetDpiForSystem|GetSystemMetricsForDpi|SetThreadDescription|GetCurrentThreadStackLimits|GetPointerType|CopyFile2|CreateFile2|GetOverlappedResultEx|SetProcessMitigationPolicy|CreateFileMappingFromApp'
bad_fn=$(printf '%s\n' "$imports" | grep -E " ($newer)$" || true)
if [ -n "$bad_dll$bad_fn" ]; then
    printf 'Imports outside the Windows 7 list:\n%s\n%s\n' "$bad_dll" "$bad_fn" >&2
    exit 1
fi
printf 'Windows 7 import check passed: %s imports\n' "$(printf '%s\n' "$imports" | wc -l)"
