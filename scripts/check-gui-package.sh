#!/usr/bin/env bash
# Smoke-test the Linux or macOS GUI packages produced by the release job.
set -euo pipefail

target=${1:?usage: check-gui-package.sh <target> [dist-dir] [binary]}
root=$(cd "$(dirname "$0")/.." && pwd)
dist=${2:-$root/dist}
bin=${3:-$root/target/$target/release/quack-gui}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME=$work/home XDG_DATA_HOME=$work/data XDG_CONFIG_HOME=$work/config XDG_CACHE_HOME=$work/cache
export QUACK_SYSTEM_DIR=$work/system QUACK_DEFAULTS_DIR=none TMPDIR=$work
mkdir -p "$HOME" "$QUACK_SYSTEM_DIR"
prefix="$work/Quack GUI"

case $target in
  *-linux-gnu)
    case $target in
      x86_64-*) deb_arch=amd64 rpm_arch=x86_64 ;;
      aarch64-*) deb_arch=arm64 rpm_arch=aarch64 ;;
    esac
    deb=("$dist"/quack-gui_*_"$deb_arch".deb)
    rpm=("$dist"/quack-gui-*-1."$rpm_arch".rpm)
    test "${#deb[@]}" = 1
    test "${#rpm[@]}" = 1
    test "$(dpkg-deb -f "${deb[0]}" Architecture)" = "$deb_arch"
    test "$(rpm -qp --queryformat '%{ARCH}' "${rpm[0]}")" = "$rpm_arch"
    dpkg-deb -x "${deb[0]}" "$work/deb"
    cmp "$bin" "$work/deb/usr/bin/quack-gui"
    desktop-file-validate "$work/deb/usr/share/applications/quack-gui.desktop"
    rpm -qpl "${rpm[0]}" > "$work/rpm-files"
    grep -Fx /usr/bin/quack-gui "$work/rpm-files"
    grep -Fx /usr/share/applications/quack-gui.desktop "$work/rpm-files"
    grep -Fx /usr/share/icons/hicolor/128x128/apps/quack-gui.png "$work/rpm-files"

    sh "$root/scripts/install.sh" --gui --prefix "$prefix" --archive "$dist/quack-gui-$target.tar.gz"
    cmp "$bin" "$prefix/bin/quack-gui"
    desktop-file-validate "$XDG_DATA_HOME/applications/quack-gui.desktop"
    test -f "$XDG_DATA_HOME/icons/hicolor/128x128/apps/quack-gui.png"
    # Wait for a visible native window, not just a process that hasn't exited yet.
    env -u WAYLAND_DISPLAY LIBGL_ALWAYS_SOFTWARE=1 xvfb-run -a bash -eu -c '
      "$1" --no-restore &
      pid=$!
      trap '\''kill "$pid" 2>/dev/null || true; wait "$pid" || true'\'' EXIT
      timeout 30s xdotool search --sync --onlyvisible --name "quack$"
      kill -0 "$pid"
    ' bash "$prefix/bin/quack-gui"
    sh "$root/scripts/install.sh" --uninstall --gui --prefix "$prefix"
    test ! -e "$prefix/bin/quack-gui"
    test ! -e "$XDG_DATA_HOME/applications/quack-gui.desktop"
    ;;
  *-apple-darwin)
    export QUACK_APP_DIR="$work/Applications"
    sh "$root/scripts/install.sh" --tui --plucked --prefix "$prefix" --archive "$dist/quack-$target.tar.gz"
    sh "$root/scripts/install.sh" --gui --prefix "$prefix" --archive "$dist/quack-gui-$target.dmg"
    app=$QUACK_APP_DIR/quack.app
    arch=${target%%-*}
    if [ "$arch" = aarch64 ]; then arch=arm64; fi
    test "$(lipo -archs "$app/Contents/MacOS/quack-gui")" = "$arch"
    test "$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Contents/Info.plist")" = quack-gui
    codesign --verify --strict "$app"
    test -x "$prefix/bin/quack-gui"
    sh -n "$prefix/bin/quack-gui"
    sh "$root/scripts/install.sh" --uninstall --gui --prefix "$prefix"
    test ! -e "$app"
    test ! -e "$prefix/bin/quack-gui"
    test ! -e "$prefix/share/quack/defaults/config.toml"
    test ! -e "$prefix/share/quack/defaults/providers.d/openai.toml"
    test -f "$prefix/share/quack/defaults/providers.d/ollama.toml"
    ;;
  *) echo "unsupported target $target" >&2; exit 1 ;;
esac
