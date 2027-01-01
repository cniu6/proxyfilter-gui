# What the .deb and .rpm run around an install, upgrade or removal. They close
# the installed program and look after its boot service; settings, profiles and
# logs in users' home folders are never touched. build-unix.sh puts these
# functions into the package scripts. Plain sh.
pf_exe=/opt/proxyfiltergui/proxyfilter
pf_unit=/etc/systemd/system/proxyfilter.service

# Ask running copies to leave. On SIGTERM the program restores the system
# settings it changed. The boot service belongs to systemd, and a program the
# user started through `proxyfilter run` is theirs: both are left alone. Nothing
# is killed by force: an old copy that stays keeps working until it is closed.
pf_stop_app() {
    pf_pids=
    for pf_link in /proc/[0-9]*/exe; do
        [ "$(readlink "$pf_link" 2>/dev/null)" = "$pf_exe" ] || continue
        pf_proc=$(dirname "$pf_link")
        pf_args=$(tr '\0' '\n' < "$pf_proc/cmdline" 2>/dev/null) || continue
        [ "$(printf '%s\n' "$pf_args" | sed -n 2p)" != run ] || continue
        if printf '%s\n' "$pf_args" | grep -qxE -e '--service|--cleanup-guard(-launch)?'; then
            continue
        fi
        pf_pid=$(basename "$pf_proc")
        kill -TERM "$pf_pid" 2>/dev/null || continue
        pf_pids="$pf_pids $pf_pid"
    done
    pf_waited=0
    for pf_pid in $pf_pids; do
        while [ "$(readlink "/proc/$pf_pid/exe" 2>/dev/null)" = "$pf_exe" ] && [ "$pf_waited" -lt 20 ]; do
            sleep 1
            pf_waited=$((pf_waited + 1))
        done
    done
}

# After the new files are in place: restart the service on them, or replace the
# copy it runs. It stays stopped if it was stopped.
pf_refresh_service() {
    [ -f "$pf_unit" ] || return 0
    "$pf_exe" --refresh-boot-service ||
        echo "ProxyFilterGUI: the background service was not updated; run: sudo $pf_exe --refresh-boot-service" >&2
}

# On removal: a service that runs the program being removed goes with it.
pf_remove_service() {
    grep -qs "^ExecStart=\"$pf_exe\" " "$pf_unit" || return 0
    systemctl disable --now proxyfilter.service >/dev/null 2>&1 || true
    rm -f "$pf_unit"
    systemctl daemon-reload >/dev/null 2>&1 || true
}
