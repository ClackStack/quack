#!/bin/sh
# Stage a signed local .app for source installs and release disk images.
set -eu

bin=${1:?usage: stage-macos-app.sh <binary> <app-dir> [defaults-dir]}
contents=${2:?missing app-dir}/Contents
defaults=${3:-}
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(awk '
  { gsub(/\r/, "") }
  /^\[/ { in_pkg = ($0 == "[workspace.package]") }
  in_pkg && /^version = / { gsub(/^version = "|"/, ""); print; exit }
' "$root/Cargo.toml")
[ -n "$version" ] || { echo "could not read workspace version from Cargo.toml" >&2; exit 1; }

mkdir -p "$contents/MacOS" "$contents/Resources"
install -m755 "$bin" "$contents/MacOS/quack-gui"
cp "$root/crates/quack-gui/icons/icon.icns" "$root/LICENSE" "$root/NOTICE" "$contents/Resources/"
sed "s/@VERSION@/${version%%[-+]*}/g" "$root/packaging/macos/Info.plist" > "$contents/Info.plist"
if [ -n "$defaults" ]; then
  plutil -insert LSEnvironment -xml '<dict/>' "$contents/Info.plist"
  plutil -insert LSEnvironment.QUACK_DEFAULTS_DIR -string "$defaults" "$contents/Info.plist"
fi
# Ad-hoc signing is required for launch on arm64; this is not a Developer ID signature.
codesign --force --sign - "${contents%/Contents}"
