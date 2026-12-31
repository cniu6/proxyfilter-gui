# Filled by installer/build-unix.sh; pf_root is the staged .deb tree, so both
# packages install the same files. Library dependencies come from the binary.
Name:           proxyfiltergui
Version:        __VERSION__
Release:        1
Summary:        Per-application proxy rules and traffic inspector
License:        MIT
URL:            https://github.com/cniu6/proxyfilter-gui
__GLIBC_REQUIRES__
Requires:       xdg-utils
Recommends:     NetworkManager
Recommends:     iproute
Suggests:       nftables

%description
ProxyFilterGUI routes traffic by application, destination and rules, and
explains why each connection took its path. Installed at
/opt/proxyfiltergui/proxyfilter, with the proxyfilter command on PATH.

%prep

%build

# What runs around install, upgrade and removal (see linux/package.sh). $1 is
# the number of versions installed once this step is over: 0 means removal.
%pre
__PACKAGE_FUNCTIONS__
pf_stop_app
exit 0

%post
__PACKAGE_FUNCTIONS__
pf_refresh_service
exit 0

%preun
__PACKAGE_FUNCTIONS__
if [ "$1" -eq 0 ]; then pf_stop_app; pf_remove_service; fi
exit 0

%install
mkdir -p "%{buildroot}"
cp -a "%{pf_root}/opt" "%{pf_root}/usr" "%{buildroot}/"

%files
%dir /opt/proxyfiltergui
/opt/proxyfiltergui/proxyfilter
/opt/proxyfiltergui/agent-readme.md
%license /opt/proxyfiltergui/LICENSE
%license /opt/proxyfiltergui/THIRD-PARTY-NOTICES.txt
/usr/bin/proxyfilter
/usr/share/applications/proxyfiltergui.desktop
/usr/share/icons/hicolor/*/apps/proxyfiltergui.png
/usr/share/icons/hicolor/scalable/apps/proxyfiltergui.svg
%doc /usr/share/doc/proxyfiltergui/copyright
