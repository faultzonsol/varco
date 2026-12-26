#!/usr/bin/env bash
# The packages people download, out of a release build.
#
#   packaging/package.sh linux|windows <folder of packaging/ffmpeg.sh> <where the packages go>
set -euo pipefail

cd "$(dirname "$0")/.."
system=$1 ffmpeg=$2 out=$3
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

licenses() { # triple, folder
  mkdir -p "$2"
  cp LICENSE "$2/LICENSE.txt"
  python3 packaging/licenses.py "$1" > "$2/PACKAGES.txt"
  cp "$ffmpeg/FFMPEG-LICENSE.txt" "$ffmpeg/DAV1D-LICENSE.txt" "$2/"
  cp crates/window/assets/fonts/Inter-LICENSE.txt "$2/"
  cp crates/window/assets/icons/LICENSE.txt "$2/ICONS-LICENSE.txt"
}

if [ "$system" = windows ]; then
  dir=$work/varco-$version
  mkdir "$dir"
  cp target/release/varco.exe "$ffmpeg/ffmpeg.exe" "$dir/"
  licenses x86_64-pc-windows-msvc "$dir/licenses"
  (cd "$work" && 7z a -tzip -mx=9 "$out/varco-$version-windows-x86_64.zip" "varco-$version" >/dev/null)
  exit
fi

dir=$work/varco-$version
mkdir "$dir"
install -m 755 target/release/varco "$ffmpeg/ffmpeg" "$dir/"
install -m 644 packaging/varco.desktop "$dir/"
install -m 644 crates/window/assets/icon.svg "$dir/varco.svg"
licenses x86_64-unknown-linux-gnu "$dir/licenses"
tar --owner=0 --group=0 -C "$work" -czf "$out/varco-$version-linux-x86_64.tar.gz" "varco-$version"

deb=$work/deb
mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/lib/varco" "$deb/usr/share/applications" "$deb/usr/share/doc/varco" \
  "$deb/usr/share/icons/hicolor/scalable/apps" "$deb/usr/share/icons/hicolor/256x256/apps"
cp "$dir/varco" "$dir/ffmpeg" "$deb/usr/lib/varco/"
ln -s ../lib/varco/varco "$deb/usr/bin/varco"
cp packaging/varco.desktop "$deb/usr/share/applications/"
cp crates/window/assets/icon.svg "$deb/usr/share/icons/hicolor/scalable/apps/varco.svg"
cp crates/window/assets/icon.png "$deb/usr/share/icons/hicolor/256x256/apps/varco.png"
cp "$dir"/licenses/* "$deb/usr/share/doc/varco/"
cp LICENSE "$deb/usr/share/doc/varco/copyright"
# What it is linked with, by the packages that have it here; the graphics libraries are opened by name.
mkdir "$work/debian"
printf 'Source: varco\n\nPackage: varco\nArchitecture: amd64\n' > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info deb/usr/lib/varco/varco deb/usr/lib/varco/ffmpeg | sed -n 's/^shlibs:Depends=//p')
cat > "$deb/DEBIAN/control" <<EOF
Package: varco
Version: $version
Architecture: amd64
Maintainer: Varco <https://github.com/faultzonsol/varco/issues>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $needs, libegl1, libgl1, libvulkan1, libwayland-client0, libwayland-cursor0, libx11-xcb1, xdg-utils
Recommends: mesa-vulkan-drivers, xdg-desktop-portal
Provides: www-browser
Section: web
Priority: optional
Homepage: https://github.com/faultzonsol/varco
Description: Web browser written in Rust
 A web browser with its window and its engine in Rust. The engine is Servo.
EOF
chmod -R u=rwX,go=rX "$deb"
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/varco_${version}_amd64.deb" >/dev/null
