#!/bin/sh
# Build the .rpm (Fedora, openSUSE and their derivatives): the app in /usr/lib/groova, a
# `groova` command, and a menu entry with its icon. Beside the app goes rpm.txt, which has
# it tell you when a new version is out instead of updating itself (dnf or zypper owns
# the files). A new .rpm installs over the old one.
#
#   linux/rpm.sh <binary> <version> <out dir>
#
# Needs rpmbuild (rpm-build), which works out the libraries it depends on. The release
# runs it in fedora:latest.
set -e

bin=$1
version=$2
out=$3
[ -f "$bin" ] && [ -n "$version" ] && [ -n "$out" ] || { echo "usage: $0 <binary> <version> <out dir>"; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
bin=$(cd "$(dirname "$bin")" && pwd)/$(basename "$bin")
mkdir -p "$out"
out=$(cd "$out" && pwd)

# A nightly is named after the version it leads up to (0.4.1-nightly.20261126): `~` puts
# it before that version and after the one before, as in the app's own updater. The file
# is named as the Arch package's is (0.4.1.nightly.20261126), without the `~`.
rpmver=$(echo "$version" | sed 's/-nightly\./~nightly./')
filever=$(echo "$version" | tr - .)
# 2.0.x was a joke: from 0.4.0 on, an epoch puts a version after it, as the app's
# updater does. The file's name leaves it out.
case $version in
    2.0.*) epoch= ;;
    *) epoch='Epoch: 1' ;;
esac
arch=$(uname -m)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg=$work/pkg

install -Dm755 "$bin" "$pkg/usr/lib/groova/groova"
echo "Installed from the .rpm. This file has Groova tell you about new versions instead of updating itself." > "$pkg/usr/lib/groova/rpm.txt"
chmod 644 "$pkg/usr/lib/groova/rpm.txt"
mkdir -p "$pkg/usr/bin"
ln -s ../lib/groova/groova "$pkg/usr/bin/groova"
install -Dm644 "$root/linux/groova.desktop" "$pkg/usr/share/applications/groova.desktop"
install -Dm644 "$root/assets/icon/icon.png" "$pkg/usr/share/icons/hicolor/256x256/apps/groova.png"
install -Dm644 "$root/LICENSE" "$pkg/usr/share/licenses/groova/LICENSE"
install -Dm644 "$root/linux/LICENSE-openssl.txt" "$pkg/usr/share/licenses/groova/LICENSE-openssl.txt"

# rpmbuild finds the libraries it links by their file names, which every rpm distribution
# provides under those names. The tray's appindicator is loaded at run time, so it's
# added by hand, Ayatana's or the older one; the Suggests has dnf and zypper pick
# Ayatana's when neither is there yet. The window's libraries (Wayland's, X11's keyboard
# one, EGL) are loaded at run time too: GTK brings most of them, but not
# libxkbcommon-x11, without which the app can't open on X11. desktop-file-utils builds
# the MIME cache that `groova://` links are found through. WebKitGTK plays sound through
# GStreamer's good plugins, without which sign-in freezes at Google's captcha (#625);
# WebKitGTK only recommends them, which dnf and zypper skip when set to, so they're
# required here, by Fedora's name or openSUSE's, for the app's architecture (a 32-bit
# copy, Steam's or Wine's, doesn't do). Recognize song records with
# parec (no library linked: it's only recommended). The binary is shipped as built: no
# debug package, and none of rpmbuild's stripping or other changes to it. There's no
# %changelog, so the build time isn't taken from it.
cat > "$work/groova.spec" <<EOF
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
%global source_date_epoch_from_changelog 0

Name: groova
$epoch
Version: $rpmver
Release: 1
Summary: Native YouTube Music client
License: GPL-3.0-only
URL: https://groova.cc
Requires: (libayatana-appindicator3.so.1()(64bit) or libappindicator3.so.1()(64bit))
Suggests: libayatana-appindicator3.so.1()(64bit)
Requires: libxkbcommon.so.0()(64bit) libxkbcommon-x11.so.0()(64bit) libwayland-client.so.0()(64bit) libwayland-egl.so.1()(64bit) libEGL.so.1()(64bit)
Requires: (gstreamer1-plugins-good%{_isa} or gstreamer-plugins-good%{_isa})
Requires: desktop-file-utils
Recommends: /usr/bin/parec

%description
A fast, native YouTube Music client.

%install
cp -a "$pkg/." %{buildroot}/

%files
/usr/lib/groova
/usr/bin/groova
/usr/share/applications/groova.desktop
/usr/share/icons/hicolor/256x256/apps/groova.png
%license /usr/share/licenses/groova
EOF

rpmbuild -bb --quiet --define "_topdir $work/rpmbuild" "$work/groova.spec"
rpm="$out/groova-$filever-1.$arch.rpm"
cp "$work"/rpmbuild/RPMS/"$arch"/*.rpm "$rpm"
echo "Built $rpm"
