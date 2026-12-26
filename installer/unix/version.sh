# Shared by the desktop and Network Extension builders. Bash 3.2 compatible.
# Keep public asset names separate from the numeric versions required by Cargo.
proxyfilter_versions() {
    local manifest=$1 label numeric expected
    label=$(sed -n '/^display-version[[:space:]]*=/ { s/^[^"]*"\([^"]*\)".*/\1/p; q; }' "$manifest") || return 1
    numeric=$(sed -n '/^version[[:space:]]*=/ { s/^[^"]*"\([^"]*\)".*/\1/p; q; }' "$manifest") || return 1
    if [ "$#" -gt 1 ]; then label=$2; fi
    if [[ "$label" =~ ^0\.[0-9][0-9]$ ]]; then
        expected="0.0.$((10#${label#0.}))"
    elif [[ "$label" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
        expected=$label
    else
        printf '%s\n' 'Invalid version. Expected 0.NN or a stable MAJOR.MINOR.PATCH.' >&2
        return 1
    fi
    if [ "$#" -eq 1 ] && [ "$expected" != "$numeric" ]; then
        printf '%s\n' 'Display version disagrees with the Cargo workspace.' >&2
        return 1
    fi
    PF_DISPLAY_VERSION=$label
    PF_NUMERIC_VERSION=$expected
}
