#!/usr/bin/env bash
# The packages people download, out of a release build.
#
#   packaging/package.sh linux|windows <folder of packaging/ffmpeg.sh, and for Linux video.sh> <where the packages go>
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
  # What varco.exe is linked with and a new Windows does not have. Visual Studio keeps it to be given along with a program.
  runtime=$(printf '%s\n' "/c/Program Files/Microsoft Visual Studio"/*/*/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT | sort -V | tail -1)
  cp "$runtime"/{msvcp140,vcruntime140,vcruntime140_1}.dll "$dir/"
  cat > "$dir/licenses/MICROSOFT-RUNTIME.txt" <<EOF
msvcp140.dll, vcruntime140.dll and vcruntime140_1.dll are Microsoft's C++ runtime, as Visual Studio has it. They are
Microsoft's, under its own license, which lets a program made with Visual Studio's tools bring them along:
https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files
EOF
  (cd "$work" && 7z a -tzip -mx=9 "$out/varco-$version-windows-x86_64.zip" "varco-$version" >/dev/null)
  exit
fi

dir=$work/varco-$version
mkdir "$dir"
install -m 755 target/release/varco "$ffmpeg/ffmpeg" "$ffmpeg/varco-video" "$dir/"
install -m 644 packaging/varco.desktop "$dir/"
install -m 644 crates/window/assets/icon.svg "$dir/varco.svg"
licenses x86_64-unknown-linux-gnu "$dir/licenses"
cat > "$dir/licenses/VARCO-VIDEO.txt" <<EOF
varco-video decodes videos on the graphics card. It is a program of its own, under Varco's license (LICENSE.txt), with
FFmpeg 9.1 linked into it, which is under the LGPL 2.1 or later (FFMPEG-LICENSE.txt).

To make it again, with a changed FFmpeg too:

- FFmpeg's sources, as they were used: ffmpeg-9.1.tar.xz, beside the packages in
  https://github.com/faultzonsol/varco/releases/tag/v$version
- its own, crates/gpu/video, and the script that builds both, packaging/video.sh:
  https://github.com/faultzonsol/varco/tree/v$version
EOF
tar --owner=0 --group=0 -C "$work" -czf "$out/varco-$version-linux-x86_64.tar.gz" "varco-$version"

deb=$work/deb
mkdir -p "$deb/DEBIAN" "$deb/usr/bin" "$deb/usr/lib/varco" "$deb/usr/share/applications" "$deb/usr/share/doc/varco" \
  "$deb/usr/share/icons/hicolor/scalable/apps" "$deb/usr/share/icons/hicolor/256x256/apps"
cp "$dir/varco" "$dir/ffmpeg" "$dir/varco-video" "$deb/usr/lib/varco/"
ln -s ../lib/varco/varco "$deb/usr/bin/varco"
cp packaging/varco.desktop "$deb/usr/share/applications/"
cp crates/window/assets/icon.svg "$deb/usr/share/icons/hicolor/scalable/apps/varco.svg"
cp crates/window/assets/icon.png "$deb/usr/share/icons/hicolor/256x256/apps/varco.png"
cp "$dir"/licenses/* "$deb/usr/share/doc/varco/"
cp LICENSE "$deb/usr/share/doc/varco/copyright"
# What it is linked with, by the packages that have it here; the graphics libraries are opened by name.
mkdir "$work/debian"
printf 'Source: varco\n\nPackage: varco\nArchitecture: amd64\n' > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info deb/usr/lib/varco/{varco,ffmpeg,varco-video} | sed -n 's/^shlibs:Depends=//p')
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
