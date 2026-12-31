#!/usr/bin/env bash
# Installs a published release, then installs newly built packages over it and
# checks what an upgrade must do: the old program is closed, its files are
# replaced, the boot service runs the new one, and the user's data stays.
# For a disposable CI machine with sudo: it installs, starts a service, removes.
# Usage: installer/check-upgrade.sh <old package> <new package> [<older new package>]
#   Linux: .deb or .rpm files (rpm is installed with --nodeps).
#   macOS: .pkg files; the third is a lower version, to check that rollback works.
set -euo pipefail
old=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
new=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
older=${3:+$(cd "$(dirname "$3")" && pwd)/$(basename "$3")}
work=$(mktemp -d)
app_data=$work/app
svc_data=$work/service
mkdir -p "$app_data" "$svc_data"

fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "ok - $*"; }
digest() { sudo cat "$1" | { sha256sum 2>/dev/null || shasum -a 256; } | cut -d' ' -f1; }

case $old in
  *.pkg)
    exe=/Applications/ProxyFilterGUI.app/Contents/MacOS/proxyfilter
    copy="/Library/Application Support/ProxyFilterGUI Service/proxyfilter"
    stale=/Applications/ProxyFilterGUI.app/Contents/Resources/left-over.txt
    install_package() { sudo installer -pkg "$1" -target / >/dev/null; }
    service_running() { sudo launchctl print system/com.proxyfiltergui.daemon 2>/dev/null | grep -q 'state = running'; }
    service_pid() { sudo launchctl print system/com.proxyfiltergui.daemon | awk '$1 == "pid" { print $3 }'; }
    ;;
  *.deb | *.rpm)
    exe=/opt/proxyfiltergui/proxyfilter
    copy=
    stale=
    if [[ $old == *.deb ]]; then
      install_package() { sudo apt-get install -y -qq --allow-downgrades "$1" >/dev/null; }
      remove_package() { sudo apt-get remove -y -qq proxyfiltergui >/dev/null; }
    else
      install_package() { sudo rpm -U --nodeps --oldpackage --replacepkgs "$1"; }
      remove_package() { sudo rpm -e --nodeps proxyfiltergui; }
    fi
    service_running() { systemctl is-active --quiet proxyfilter; }
    service_pid() { systemctl show -p MainPID --value proxyfilter; }
    ;;
  *) fail "unknown package: $old" ;;
esac

echo "== a running program is closed, its data stays"
install_package "$old"
[ -x "$exe" ] || fail "the old release did not install"
# With rights, as its default engine needs them on a fresh machine.
app_running() { pgrep -f -- "--headless --data-dir $app_data" >/dev/null; }
sudo "$exe" --headless --data-dir "$app_data" >"$work/app.log" 2>&1 &
sleep 8
app_running || { cat "$work/app.log"; fail "the old program did not stay running"; }
echo mine >"$app_data/my-file"
[ -z "$stale" ] || echo old | sudo tee "$stale" >/dev/null
install_package "$new"
sleep 2
! app_running || fail "the old program is still running after the upgrade"
ok "the running program was closed"
[ "$(cat "$app_data/my-file")" = mine ] || fail "user data changed"
ls "$app_data"
ok "user data is as it was"
if [ -n "$stale" ]; then
  [ ! -e "$stale" ] || fail "a file of the old version is left in the app"
  ok "nothing of the old bundle is left"
fi

echo "== the boot service moves to the new program"
# Hosted runner images leave /opt writable by everyone. No real system does, and
# the program rightly refuses to run a service from there.
[ -n "$copy" ] || sudo chmod go-w /opt
install_package "$old"
sudo "$exe" --install-boot-service "$svc_data"
sleep 5
service_running || fail "the old service did not start"
before=$(service_pid)
install_package "$new"
for _ in $(seq 30); do
  if service_running; then break; fi
  sleep 1
done
if ! service_running; then
  if [ -n "$copy" ]; then
    sudo grep -i proxyfilter /var/log/install.log | tail -n 20 || true
    sudo launchctl print system/com.proxyfiltergui.daemon || true
  else
    systemctl status proxyfilter --no-pager || true
  fi
  fail "the service is not running after the upgrade"
fi
[ "$(service_pid)" != "$before" ] || fail "the service was not restarted"
if [ -n "$copy" ]; then
  [ "$(digest "$copy")" = "$(digest "$exe")" ] || fail "the service still has the old copy"
fi
ok "the service runs the new program"

if [ -n "$older" ]; then
  echo "== an older package installs over a newer one"
  want=$(digest "$exe")
  install_package "$older"
  version=$(defaults read /Applications/ProxyFilterGUI.app/Contents/Info CFBundleShortVersionString)
  [[ $older == *"-$version-"* ]] || fail "rollback was skipped: version $version"
  [ "$(digest "$exe")" = "$want" ] || fail "unexpected program after the rollback"
  ok "rollback to $version"
fi

if [ -n "$copy" ]; then
  sudo "$exe" --uninstall-boot-service "$svc_data"
else
  echo "== removal takes the service and leaves the data"
  remove_package
  ! service_running || fail "the service is still running"
  [ ! -e /etc/systemd/system/proxyfilter.service ] || fail "the unit is left"
  [ "$(cat "$app_data/my-file")" = mine ] || fail "removal changed user data"
  ok "removed, data kept"
fi
echo "PASS upgrade checks"
