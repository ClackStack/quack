#!/usr/bin/env bash
# Build native desktop releases without bundling the shared defaults.
#
#   scripts/package-gui.sh <target-triple> [out-dir] [path/to/quack-gui[.exe]]
#
# Linux (glibc): quack-gui_<version>_<deb-arch>.deb,
#                quack-gui-<version>-1.<rpm-arch>.rpm, quack-gui-<target>.tar.gz
# macOS:         quack-gui-<target>.dmg
# Windows:       quack-gui-<target>-setup.exe
# Set QUACK_GUI_BUNDLES to a comma-separated subset (deb,rpm,tar.gz / dmg / nsis).
set -euo pipefail

target=${1:?usage: package-gui.sh <target-triple> [out-dir] [binary]}
root=$(cd "$(dirname "$0")/.." && pwd)
out=${2:-$root/dist}
bin=${3:-}

die() { echo "package-gui.sh: $*" >&2; exit 1; }

case $target in
  *-musl*) die "GUI releases require glibc; unsupported target '$target'" ;;
  x86_64-unknown-linux-gnu)
    deb_arch=amd64 rpm_arch=x86_64 default_bundles=deb,rpm,tar.gz
    ;;
  aarch64-unknown-linux-gnu)
    deb_arch=arm64 rpm_arch=aarch64 default_bundles=deb,rpm,tar.gz
    ;;
  x86_64-apple-darwin | aarch64-apple-darwin) default_bundles=dmg ;;
  x86_64-pc-windows-msvc | aarch64-pc-windows-msvc) default_bundles=nsis ;;
  *) die "unsupported target '$target'" ;;
esac

IFS=',' read -ra bundles <<< "${QUACK_GUI_BUNDLES:-$default_bundles}"
for bundle in "${bundles[@]}"; do
  case "$target:$bundle" in
    *-linux-gnu:deb) tool=dpkg-deb ;;
    *-linux-gnu:rpm) tool=rpmbuild ;;
    *-linux-gnu:tar.gz) tool=tar ;;
    *-apple-darwin:dmg) tool=hdiutil ;;
    *-windows-msvc:nsis) tool=makensis ;;
    *) die "unsupported bundle '$bundle' for $target" ;;
  esac
  command -v "$tool" >/dev/null || die "$tool is needed to build the $bundle bundle"
  if [ "$bundle" = deb ]; then
    command -v dpkg-shlibdeps >/dev/null || die "dpkg-shlibdeps (dpkg-dev) is needed to build the deb bundle"
  fi
done

version=$(awk '
  { gsub(/\r/, "") }
  /^\[/ { in_pkg = ($0 == "[workspace.package]") }
  in_pkg && /^version = / { gsub(/^version = "|"/, ""); print; exit }
' "$root/Cargo.toml")
[ -n "$version" ] || die "could not read workspace version from Cargo.toml"

if [ -z "$bin" ]; then
  target_root=${CARGO_TARGET_DIR:-$root/target}
  if command -v cygpath >/dev/null; then target_root=$(cygpath -u "$target_root"); fi
  case $target_root in /*) ;; *) target_root=$root/$target_root ;; esac
  bin=$target_root/$target/release/quack-gui
  case $target in *-windows-msvc) bin=$bin.exe ;; esac
  (cd "$root" && cargo build --release --locked -p quack-gui --target "$target")
fi
[ -f "$bin" ] || die "no binary at $bin"

mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
icons=$root/crates/quack-gui/icons
summary="Desktop coding agent for open-weight models"
description="Native desktop client for quack, a local-first coding agent for open-weight models."
homepage=https://quack.clackstack.dev

lay_out_linux() {
  local dir=$1
  install -Dm755 "$bin" "$dir/bin/quack-gui"
  install -Dm644 "$root/packaging/linux/quack-gui.desktop" "$dir/share/applications/quack-gui.desktop"
  install -Dm644 "$icons/32x32.png" "$dir/share/icons/hicolor/32x32/apps/quack-gui.png"
  install -Dm644 "$icons/128x128.png" "$dir/share/icons/hicolor/128x128/apps/quack-gui.png"
  install -Dm644 "$icons/128x128@2x.png" "$dir/share/icons/hicolor/256x256/apps/quack-gui.png"
  install -Dm644 "$root/LICENSE" "$dir/share/doc/quack-gui/copyright"
  install -Dm644 "$root/NOTICE" "$dir/share/doc/quack-gui/NOTICE"
}

package_deb() {
  local dir=$stage/deb size shlibs
  lay_out_linux "$dir/usr"
  mkdir -p "$dir/DEBIAN" "$stage/debian"
  size=$(du -sk "$dir/usr" | cut -f1)
  printf 'Source: quack-gui\n\nPackage: quack-gui\nArchitecture: any\n' > "$stage/debian/control"
  shlibs=$(cd "$stage" && dpkg-shlibdeps -O -e"$dir/usr/bin/quack-gui")
  shlibs=${shlibs#shlibs:Depends=}
  # The window backend loads these at runtime, so they do not appear in shlibs.
  cat > "$dir/DEBIAN/control" <<EOF
Package: quack-gui
Version: $version
Architecture: $deb_arch
Maintainer: Paul Hovey <paul@paulhovey.org>
Installed-Size: $size
Section: devel
Priority: optional
Homepage: $homepage
Depends: ${shlibs:+$shlibs, }libwayland-client0, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0
Description: $summary
 $description
EOF
  dpkg-deb --root-owner-group --build "$dir" "$dest" >/dev/null
}

package_rpm() {
  local rpmroot=$stage/rpm rpm_version=${version//-/_}
  lay_out_linux "$rpmroot/files/usr"
  cat > "$rpmroot/quack-gui.spec" <<EOF
Name: quack-gui
Version: $rpm_version
Release: 1
Summary: $summary
License: Apache-2.0
URL: $homepage
Requires: libwayland-client.so.0()(64bit), libX11.so.6()(64bit), libX11-xcb.so.1()(64bit), libxcb.so.1()(64bit), libXcursor.so.1()(64bit), libXi.so.6()(64bit), libxkbcommon.so.0()(64bit), libxkbcommon-x11.so.0()(64bit)

%description
$description

%install
mkdir -p %{buildroot}
cp -a "$rpmroot/files/." %{buildroot}/

%files
/usr/bin/quack-gui
/usr/share/applications/quack-gui.desktop
/usr/share/icons/hicolor/*/apps/quack-gui.png
%dir /usr/share/doc/quack-gui
%license /usr/share/doc/quack-gui/copyright
%doc /usr/share/doc/quack-gui/NOTICE
EOF
  rpmbuild --quiet -bb --target "$rpm_arch" --define "_topdir $rpmroot" \
    --define '_build_id_links none' "$rpmroot/quack-gui.spec"
  cp "$rpmroot/RPMS/$rpm_arch/$(basename "$dest")" "$dest"
}

package_dmg() {
  local image=$stage/dmg contents=$stage/dmg/quack.app/Contents
  mkdir -p "$contents/MacOS" "$contents/Resources"
  install -m755 "$bin" "$contents/MacOS/quack-gui"
  cp "$icons/icon.icns" "$root/LICENSE" "$root/NOTICE" "$contents/Resources/"
  sed "s/@VERSION@/${version%%[-+]*}/g" "$root/packaging/macos/Info.plist" > "$contents/Info.plist"
  # Ad-hoc signing is required for launch on arm64; this is not a Developer ID signature.
  codesign --force --sign - "$image/quack.app"
  ln -s /Applications "$image/Applications"
  hdiutil create -quiet -ov -fs HFS+ -format UDZO -volname Quack -srcfolder "$image" "$dest"
}

package_nsis() {
  local dir=$stage/nsis
  mkdir "$dir"
  cp "$bin" "$dir/quack-gui.exe"
  cp "$icons/icon.ico" "$root/LICENSE" "$root/NOTICE" "$root/packaging/windows/quack-gui.nsi" "$dir/"
  (
    cd "$dir"
    if command -v cygpath >/dev/null; then
      MSYS2_ARG_CONV_EXCL='*' makensis "/DVERSION=$version" quack-gui.nsi
    else
      makensis "-DVERSION=$version" quack-gui.nsi
    fi
  ) >&2
  cp "$dir/quack-gui-setup.exe" "$dest"
}

for bundle in "${bundles[@]}"; do
  case $bundle in
    deb) dest=$out/quack-gui_${version}_${deb_arch}.deb; package_deb ;;
    rpm) dest=$out/quack-gui-${version//-/_}-1.$rpm_arch.rpm; package_rpm ;;
    tar.gz)
      dest=$out/quack-gui-$target.tar.gz
      lay_out_linux "$stage/quack-gui-$target"
      tar -C "$stage" -czf "$dest" "quack-gui-$target"
      ;;
    dmg) dest=$out/quack-gui-$target.dmg; package_dmg ;;
    nsis) dest=$out/quack-gui-$target-setup.exe; package_nsis ;;
  esac
  printf '%s\n' "$dest"
done
