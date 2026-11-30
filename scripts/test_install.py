"""Offline regression tests for local installs; no Cargo build or package manager runs."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(sys.platform == "linux", "tests exercise Linux desktop integration")
class InstallTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.prefix = self.tmp / 'Quack $GUI "local"'
        self.bindir = self.prefix / "bin"
        self.defaults = self.prefix / "share/quack/defaults"
        self.desktop = self.tmp / "data/applications/quack-gui.desktop"
        self.stubs = self.tmp / "stubs"
        self.stubs.mkdir()
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.env = {
            **os.environ,
            "HOME": str(self.home),
            "XDG_DATA_HOME": str(self.tmp / "data"),
            "TMPDIR": str(self.tmp),
            "QUACK_INSTALL_PREFIX": str(self.prefix),
            "QUACK_INSTALL_SYSROOT": str(self.tmp / "system"),
            "PATH": f"{self.stubs}{os.pathsep}{os.environ['PATH']}",
            "CARGO_TARGET_DIR": str(self.tmp / "cargo-target"),
            "CARGO_BUILD_TARGET": "x86_64-unknown-linux-gnu",
            "CARGO_CALLS": str(self.tmp / "cargo-calls"),
        }
        self.stub("curl", "exit 97")
        self.stub("wget", "exit 97")
        self.stub("cargo", '''
printf '%s\n' "$*" >> "$CARGO_CALLS"
dir="$CARGO_TARGET_DIR/$CARGO_BUILD_TARGET/release"
mkdir -p "$dir"
for arg do
    case $arg in
        quack-cli) bin=quack ;;
        quack-gui) bin=quack-gui ;;
        *) continue ;;
    esac
    printf '#!/bin/sh\nif [ "${1:-}" = --show-defaults ]; then echo "$QUACK_DEFAULTS_DIR"; else echo %s; fi\n' "$bin" > "$dir/$bin"
    chmod +x "$dir/$bin"
done
''')
        # Simulate an installed distro package. Removing a custom prefix must not touch it.
        self.stub("dpkg-query", "echo 'install ok installed'")
        self.stub("rpm", '[ "$1" = -q ] && exit 1; touch "$TMPDIR/touched-package-manager"; exit 98')
        for name in ("apt-get", "dpkg", "sudo", "doas"):
            self.stub(name, 'touch "$TMPDIR/touched-package-manager"; exit 98')

    def stub(self, name, body):
        path = self.stubs / name
        path.write_text(f"#!/bin/sh\nset -eu\n{body}\n")
        path.chmod(0o755)

    def command(self, *args, ok=True):
        result = subprocess.run(
            args, cwd=ROOT, env=self.env, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(result.returncode == 0, ok, result.stdout + result.stderr)
        self.assertFalse((self.tmp / "touched-package-manager").exists())
        return result.stdout + result.stderr

    def assert_installed_together(self):
        self.assertEqual(
            (self.tmp / "cargo-calls").read_text().splitlines(),
            ["build --release --locked --target x86_64-unknown-linux-gnu -p quack-cli -p quack-gui"],
        )
        self.assertEqual(self.command(self.bindir / "quack").strip(), "quack")
        self.assertEqual(self.command(self.bindir / "quack-gui").strip(), "quack-gui")
        self.assertTrue((self.defaults / "profiles.d/generic/profile.toml").is_file())
        self.assertIn("Icon=quack-gui", self.desktop.read_text())
        if shutil.which("desktop-file-validate"):
            self.command("desktop-file-validate", self.desktop)

    def test_source_install_and_gui_uninstall_share_defaults(self):
        self.command("sh", "scripts/install.sh", "--from-source", "--tui", "--gui")
        self.assert_installed_together()
        self.command("sh", "scripts/install.sh", "--uninstall", "--gui")
        self.assertFalse((self.bindir / "quack-gui").exists())
        self.assertFalse(self.desktop.exists())
        self.assertTrue((self.bindir / "quack").is_file())
        self.assertTrue((self.defaults / "config.toml").is_file())

    def test_combined_source_install_preserves_plucked_defaults_until_full(self):
        local_providers = set()
        for path in (ROOT / "defaults/providers.d").glob("*.toml"):
            host = urlsplit(tomllib.loads(path.read_text())["base_url"]).hostname
            if host and (host in {"localhost", "::1"} or host.startswith("127.")):
                local_providers.add(path.name)
        self.assertTrue(local_providers)

        def assert_plucked():
            self.assertFalse((self.defaults / "config.toml").exists())
            self.assertEqual(
                {path.name for path in (self.defaults / "providers.d").glob("*.toml")},
                local_providers,
            )
            self.assertTrue((self.defaults / "profiles.d/generic/profile.toml").is_file())

        install = ("sh", "scripts/install.sh", "--from-source")
        self.command(*install, "--tui", "--gui", "--plucked")
        self.assert_installed_together()
        assert_plucked()
        self.command(*install, "--gui")
        assert_plucked()
        self.command(*install, "--gui", "--full")
        self.assertTrue((self.defaults / "config.toml").is_file())
        self.assertTrue((self.defaults / "providers.d/openai.toml").is_file())

    @unittest.skipUnless(shutil.which("task"), "Go Task is not installed")
    def test_task_install_adds_gui_to_an_existing_tui(self):
        self.bindir.mkdir(parents=True)
        tui = self.bindir / "quack"
        tui.write_text("old TUI")
        tui.chmod(0o755)
        self.command("task", "install")
        self.assert_installed_together()

    def test_macos_source_install_stages_an_app_and_a_quoted_wrapper(self):
        self.stub("uname", "echo Darwin")
        self.stub("codesign", 'test -x "$4/Contents/MacOS/quack-gui"')
        self.stub("plutil", 'test "$1" = -insert')
        app_dir = self.tmp / "Quack's $Apps"
        self.env["QUACK_APP_DIR"] = str(app_dir)
        self.env["CARGO_BUILD_TARGET"] = "aarch64-apple-darwin"
        self.env.pop("QUACK_DEFAULTS_DIR", None)
        self.command("sh", "scripts/install.sh", "--from-source", "--gui")
        self.assertTrue((app_dir / "quack.app/Contents/Info.plist").is_file())
        self.assertEqual(self.command(self.bindir / "quack-gui", "--show-defaults").strip(), str(self.defaults))
        self.command("sh", "scripts/install.sh", "--uninstall", "--gui")
        self.assertFalse((app_dir / "quack.app").exists())

    def test_linux_release_archive_installs_the_gui_and_icon(self):
        gui = self.stubs / "quack-gui"
        self.stub("quack-gui", "echo packaged-gui")
        self.env["QUACK_GUI_BUNDLES"] = "tar.gz"
        target = self.env["CARGO_BUILD_TARGET"]
        self.command("bash", "scripts/package-gui.sh", target, self.tmp, gui)
        archive = self.tmp / f"quack-gui-{target}.tar.gz"
        with tarfile.open(archive) as payload:
            self.assertFalse(any("defaults" in Path(name).parts for name in payload.getnames()))
        self.command("sh", "scripts/install.sh", "--archive", archive)
        self.assertTrue((self.tmp / "data/icons/hicolor/128x128/apps/quack-gui.png").is_file())
        self.assertEqual(self.command(self.bindir / "quack-gui").strip(), "packaged-gui")
        self.assertFalse((self.bindir / "quack").exists())

    def test_gui_flag_rejects_a_tui_archive_before_unpacking(self):
        archive = self.tmp / "quack-x86_64-unknown-linux-musl.tar.gz"
        archive.touch()
        output = self.command("sh", "scripts/install.sh", "--gui", "--archive", archive, ok=False)
        self.assertIn("is a TUI archive", output)
        self.assertFalse(self.prefix.exists())


if __name__ == "__main__":
    unittest.main()
