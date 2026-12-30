# 14 — Packaging & Distribution

## Principle

The **binary** and the **defaults** stay separate on disk (nothing is compiled in), and each
release publishes a **single** CLI binary/package (`quack`) and a **single** desktop GUI
binary/package (`quack-gui`) per target — never separate `-plucked` builds (simplified
2026-11-15 from the earlier two-flavour split). Both apps share one on-disk `defaults/`
directory; `install.sh --plucked` / `install.ps1 -Plucked` (and `scripts/copy-defaults.sh
--plucked`) handle filtering out hosted-service providers and `defaults/config.toml` at
install time. The core prompt (`generic`) and the `explore` and `general` sub-agents are
compiled into the binary from the bundle's own files, so the binary alone is a complete
agent.

| Part | Contains | Who removes what |
|---|---|---|
| binary | Engine, adapters (per features), grammars (per features), two themes, the `generic` profile and `explore`/`general` agents (from the bundle's files, `include_str!`), empty fallback profile, minimal deny-list floor | Recompile with fewer features; `enabled = false` files turn the compiled-in items off |
| defaults bundle | `providers.d/`, `profiles.d/`, `agents.d/`, `mcp.d/` (examples, disabled), `lsp.d/`, `hooks.d/` (example, disabled), `themes/`, `grammars/` queries, `schemas/`, `compat.toml` (other-harness detection list), `catalog.json`, `config.toml` | Delete files; `--plucked` (`-Plucked`) leaves out hosted-service providers and `config.toml` |

| Install mode | Result |
|---|---|
| Default (`install.sh`, asks; `install.ps1`) | `quack` + `quack-gui` + full shared `defaults/` bundle |
| Linux system package (default when apt/dpkg or dnf/yum/zypper tooling and root/sudo exist) | `quack` and/or `quack-gui` as `.deb`/`.rpm`: binaries in `/usr/bin`, shared `defaults/` in `/usr/share/quack/defaults`, desktop entry registered by the package |
| `--pkg deb\|rpm\|archive` (`install.sh`) | force the Linux install format; `deb`/`rpm` cannot be combined with `--binary-only`, `--prefix`, `--archive` or `--from-source` |
| `--plucked` (`-Plucked`) | same `quack` / `quack-gui` binaries + shared `defaults/` without `config.toml` or off-machine `providers.d/*.toml` (`scripts/copy-defaults.sh`, `install.sh`, `install.ps1`); works with `.deb`/`.rpm` and archives, and updates preserve it unless `--full` (`-Full`) is passed |

## Where defaults live after install

Defaults are installed into a **read-only shared data directory**, which is loaded as an extra layer *beneath* the system layer:

| OS | Defaults dir |
|---|---|
| Linux (package) | `/usr/share/quack/defaults/` |
| Linux/macOS (tarball / install script) | `<prefix>/share/quack/defaults/` beside `<prefix>/bin/quack` (default prefix `~/.local`) |
| macOS (Homebrew) | `$(brew --prefix)/share/quack/defaults/` |
| Windows (MSI) | `%ProgramFiles%\quack\defaults\` |
| Windows (zip / install script) | `defaults\` beside `quack.exe` (default `%LOCALAPPDATA%\Programs\quack\`) |
| Fallback | `<user data>/defaults/` |
| Override | `QUACK_DEFAULTS_DIR`, or `[defaults] dir = ""` in system config, or `dir = "none"` to disable |

So the full precedence becomes: **compiled settings defaults → defaults bundle → system → user → project → env → CLI**.

Users or companies remove a capability in one of three ways:
1. Delete the file from the defaults directory (or don't install the bundle at all).
2. Override it with `enabled = false` in user/system `providers.d/<id>.toml`.
3. Set `[defaults] dir = "none"` and ship only their own files in the system layer.

`quack defaults list` shows which defaults are active and which are overridden or disabled, and where each comes from.

### How updates reach the user (2026-11-11)

A full install replaces the defaults folder as a whole (see the release artifacts section),
and nothing is ever merged into the user's folders: layering is the merge. Provider files
are the one item kind whose fields merge across layers
([01](01-configuration.md#merge-rules)): a user-layer file with the same id overrides only
the fields it sets, and every field it leaves out — the model list above all, where churn
is constant — still comes from the bundled file beneath. Setup relies on this: keying a
bundled service writes a minimal override (`base_url` and the `api_key` line), so a new
bundle's models reach existing installs with no migration at all. A `--plucked` install uses
the same mechanism with hosted providers left out of the installed bundle.

As a backstop for overrides written before this (full copies, which pin the model list)
and for hand-made ones, drift detection compares any provider file above the bundle that
declares its own `models` with the bundled file it overrides: `quack doctor` flags each
one whose list moved on (Warn, naming what the bundle adds and drops), and `/models` says
so in the provider's note. The fix it names is to edit the file, or remove its `models`
list to follow the bundle's. Files without a `models` list never drift.

## First-run experience

When no provider is configured:
- The startup panel shows **"No providers configured"** with the paths that were searched.
- `quack setup` (also reachable from the panel) is an interactive wizard:
  1. Lists provider files found in the defaults dir, and lets the user enable one by copying it to the user layer (`toml_edit`, comments preserved).
  2. Offers **local server detection**, but only when the user explicitly picks it: it probes `localhost:11434` (Ollama), `:8080` (llama.cpp), `:8000` (vLLM), `:1234` (LM Studio), `:30000` (SGLang). These are loopback only.
  3. Asks for the API key, using the secret form of the user's choice (env / keyring / file / cmd).
  4. Runs model discovery and picks a default model.
- Local-server setup works without internet access. Hosted discovery and subscription sign-in contact only the configured provider and issuer when selected.
- Goal: from install to a first working turn **in under a minute** on a machine already running a local server. Detection is also offered from the startup panel's "No providers configured" state, so users don't need to know about `quack setup`. Detected servers are written as minimal provider files (just `base_url`, plus `api = "ollama"` for Ollama), following [01](01-configuration.md).

### As implemented (2026-10-18)

- `quack setup` asks one question at a time and reads plain lines, so it can also be scripted through stdin. It offers three choices:
  1. **Look for servers on this machine.** It probes 127.0.0.1 on ports 11434, 8080, 8000, 1234 and 30000, waiting 1.5 s on each. A server counts only when it answers with a model list.
  2. **Use a hosted service** from the configured ones (out of the box, the bundle's open-model services and model makers' APIs and coding plans), grouped by each file's `group`. A service whose key is set is used as is. Otherwise the key goes into the OS credential store and a **minimal override** is written to the user layer (`base_url` and `api_key = { keyring = "<id>" }` only), or the wizard offers a key file or says which variable to set.
  3. **Add a server by URL.** An optional key is stored in the credential store, or in a key file where no Secret Service runs.

  It then lists the provider's models and saves the chosen one as `model.default`.
- `/setup` in the TUI runs the same local detection and shows one row per server and model. Enter writes the provider file and switches to that model, which becomes `model.default` only if none is set. A server that a configured provider already points at is reused rather than written again.
- Files written are minimal: a comment and `base_url`, plus `api_key` when a key was given. If the id is already taken, a number is added (`server-2`). A server that a configured provider already points at is reused. A provider the system policy would disable is refused.
- The wizard and `/setup` only offer the loaded providers; the binary contains no server addresses ([02](02-providers.md#servers-not-engines-2026-10-18)). Option 1 probes the loopback ones; option 3 takes any URL.
- The "no providers configured" startup message names `/setup` and `quack setup`.
- Code: `quack-core/src/setup.rs` (shared), `quack-cli/src/setup.rs` (wizard), `Op::DetectServers` / `Op::AddProvider`.

### Setup in the TUI (2026-10-20)

Someone who installs with `--plucked` and runs `quack` should not have to know about `quack setup`. So the TUI now covers all three of the wizard's choices:
- **It opens on its own.** When startup ends with no model ready and no `[model] default` configured, `/setup` opens once, unless a trust prompt is waiting. That offer does not probe anything: "find servers on this machine" waits for Enter, so detection still runs only when asked. Typing `/setup` yourself probes at once, as before.
- **Three tabs:** *This machine* (detection, as before), *Hosted services* (the configured services with API keys or subscription sign-in, from `Op::ListServices`; with no defaults bundle this tab says so and points to the next one), and *Any server* (by URL, plus how to write a provider file by hand).
- **Keys are typed into a prompt box** that shows them as dots. Entering a key was earlier left to `quack setup` so that keys never went through the TUI. It is allowed now with these limits: the key never enters the input, its history or the transcript. It travels in `Op::SetProviderKey` / `Op::AddServer` as a `SecretText`, whose `Debug` output is redacted. The engine stores it in the OS credential store under the provider id (on `spawn_blocking`, because Linux shells out to `secret-tool`) and writes only `api_key = { keyring = "<id>" }`. Where there is no Secret Service (headless Linux: a server, WSL, a container), the engine saves the key to `keys/<id>.key` in the user layer (mode 0600) instead, points the provider file at it with `api_key = { file = ... }`, and says so in the note of `Event::ProviderAdded`; the prompt's help text says the same up front, so the user always knows how to use `env`, `file` or `cmd` instead.
- **A URL** is checked for `http(s)://`, and the id comes from the host (`setup::id_from_url`, shared with the wizard). It asks no name question.
- **Then the model:** once the engine replies with `Event::ProviderAdded`, it sends `Event::ModelCatalog` for that provider alone, and the TUI opens `/models` on it. A model picked there is saved as `model.default` when none is set, so the next start uses it. A ready hosted service goes straight to `/models`, filtered to its id.
- Tests: `core/tests/setup.rs` (adding a server by URL, listing services, refusals), and the TUI tests `first_run_offers_setup_and_adds_a_server_by_url` (the key is never drawn, never in `Debug`, never in the input) and `setup_is_not_offered_when_a_model_is_ready_and_esc_backs_out_of_a_prompt`.

### Subscription sign-in (2026-11-10)

Hosted services in both setup interfaces include configured `[auth]` providers, including
the bundle's ChatGPT plan. Selecting one without a usable saved sign-in opens its browser
flow, shows a URL that can be opened manually, and requires consent to use the plan. The TUI
keeps the URL in a copyable modal; Escape or Ctrl-C cancels the pending listener. A failed or
declined sign-in returns to setup, while success continues to model selection. Saved sign-ins
with refresh credentials and plan consent go straight to the model list. No API-key prompt
or provider-file rewrite is involved for subscriptions. Credentials use the existing private
auth files in the user data directory. Standalone `quack login` remains supported.

The TUI uses `Op::SignIn` and `Event::SignInUrl` / `Event::SignInResult`; authentication stays
in the engine and the browser launch stays in the client. Model discovery reads the same
resolved credential directory. Unsupported sign-in builds report their existing feature
error when selected. Tests cover listing and readiness, consent, browser callbacks, cancel,
retry, copying the URL without adding it to history, and saving a selected model.

### Keys without a Secret Service (2026-11-09)

On headless Linux (a server, WSL, a container) there is no Secret Service, so `secret-tool`
fails even when the binary is installed. `keyring::available()` (`quack-config`) probes for
a reachable service and classifies the error; `quack doctor` uses the probe, not just the
binary. The engine and the wizard still prefer the OS credential store, but fall back to a
key file (`keys/<id>.key` in the user layer, mode 0600) when it is not reachable, pointing
the provider file at `api_key = { file = ... }` and saying so. `quack setup`'s hosted step
also offers the key file and the environment variable explicitly, with the keyring first
only where it works. Every keyring failure message names the ways around it (`env`,
`file`, `cmd`).

## Release artifacts

### As implemented (2026-10-18)

Pushing a `v*` tag runs `.github/workflows/release.yml`. It builds each target, packs it with
`scripts/package.sh`, and publishes a GitHub release. cargo-dist was dropped: it has no
notion of two flavours of one binary, and the hand-written workflow is about 60 lines.

Before building, the workflow runs `scripts/set-version.sh "${GITHUB_REF_NAME#v}"`, which
stamps the tag into `[workspace.package] version` and refreshes `Cargo.lock` for the
workspace members, so `--locked` still passes. Every crate inherits the version
(`version.workspace = true`), which means `quack --version`, the `quack update` comparison
and the CycloneDX SBOM all report the release instead of the tree's possibly stale
`0.1.0`; the Homebrew formulas' `assert_match version.to_s` on `quack --version` depends
on this. The version committed to the tree can lag behind the tags; nothing writes it
back.

| Target | Archives |
|---|---|
| `x86_64`/`aarch64-unknown-linux-musl` (static) | `quack-<target>.tar.gz` |
| `x86_64`/`aarch64-apple-darwin` | `quack-<target>.tar.gz` |
| `x86_64`/`aarch64-pc-windows-msvc` | `quack-<target>.zip` |
| All | `install.sh`, `install.ps1`, `SHA256SUMS` |

Asset names carry no version, so `releases/latest/download/<name>` always works; the
version is the release tag. Unix archives are a prefix (`bin/quack`,
`share/quack/defaults/`), Windows archives are flat (`quack.exe`, `defaults\`), matching
where the binary looks for its bundle.

The website also serves the installers as `https://quack.clackstack.dev/install.sh` and
`install.ps1`, copied from `scripts/` when it builds (`website/vite.config.ts`), so the
short URL the README and the site show is always the current script; the release asset
stays pinned to its tag.

The install scripts (`scripts/install.sh` for Linux and macOS, `scripts/install.ps1` for
Windows) install **both** the TUI (`quack`) and desktop GUI (`quack-gui`) by default (since
installing one does not install the other, while both share one core, shared `defaults/`
directory, config, sessions, memory and history), check them against `SHA256SUMS`, and
install/verify defaults. `install.sh` with no `--tui`/`--gui` **asks** what to install —
both (the default on a fresh install), or only one — and when quack is already installed
anywhere (`$bindir`, on `PATH`, or as a deb/rpm package) the prompt defaults to what is
there, so re-running the script updates in place instead of adding the other app; with no
terminal to ask (CI, scripts) the default is taken silently. `--uninstall` likewise removes
what is installed, through `apt`/`dpkg` or `rpm` when a package owns it.

On Linux the script detects whether `quack` or `quack-gui` (including legacy `quack-plucked`/
`quack-gui-plucked`) is already installed as a `.deb` or `.rpm` package and updates it with
that same package format, failing with an actionable message (pointing to `--pkg archive`)
rather than silently falling back to the musl archive when root/sudo, package assets, or
archive-only flags (`--binary-only`) conflict. `--plucked` works directly with `.deb` and
`.rpm` packages too (stripping `config.toml` and non-loopback `providers.d/*.toml` from
`/usr/share/quack/defaults`), and re-running without `--plucked` keeps an existing plucked
install plucked unless `--full` is passed. On a fresh install it prefers a
**system package**: `quack_<v>_<arch>.deb` via `apt-get`/`dpkg` when apt/dpkg tooling and
root or sudo exist (checking `apt-get` vs `dnf`/`microdnf`/`yum`/`zypper` before bare `dpkg`/
`rpm`), else `quack-<v>-<arch>.rpm`, else the self-contained archive under `--prefix`. "latest"
is resolved via GitHub's `/releases/latest` redirect first (no API rate limit), falling back to
the GitHub API and direct package-name lookup in `SHA256SUMS` so API failures never demote a
package install to the archive. A GUI-only package install still fetches the TUI archive for
the shared `defaults/`, which are laid out under `/usr/share/quack/defaults`; an earlier
non-package copy in `$bindir` is dropped so the two cannot shadow each other on `PATH`. `--pkg
deb|rpm|archive` forces a format.

- `--tui` (`-Tui`, alias `--cli` / `-Cli`): install or uninstall only the TUI (`quack`) and its
  defaults bundle.
- `--gui` (`-Gui`): install or uninstall only the native desktop GUI (`quack-gui` system package
  or tarball on glibc Linux with a `.desktop` entry, `quack.app` + CLI wrapper on macOS, or silent NSIS `-setup.exe`
  on Windows). Without `--binary-only` or `--archive`, the installer downloads the matching `quack`
  archive to extract shared `defaults/` without installing the `quack` binary.
- `--plucked` (`-Plucked`): install the same `quack` and/or `quack-gui` binaries while filtering
  `config.toml` and non-loopback `providers.d/*.toml` out of the installed `defaults/` folder
  (works across `.deb`/`.rpm` packages, release archives, `--from-source`, and `.tar.gz`/`.zip`
  `--archive` installs; updates preserve plucked state automatically unless `--full` / `-Full`
  is passed).
- `--binary-only` (`-BinaryOnly`): update binaries only. Existing defaults are left alone; a
  fresh install this way runs on the compiled-in core.
- `--pkg deb|rpm|archive` (`install.sh`, Linux only): force the install format instead of
  matching an existing `.deb`/`.rpm` installation or the default system-package check. `deb`
  and `rpm` cannot be combined with `--binary-only`, `--prefix`, `--archive` or
  `--from-source`, which use the archive (`--pkg archive` works alongside `--plucked`,
  `--binary-only` and `--prefix`).
- `--prefix`, `--version`, `--archive FILE` (offline installs of `.tar.gz`/`.zip`/`.AppImage`/`.dmg`/`-setup.exe`),
  `--from-source [DIR]` (build a checkout with Cargo), `--uninstall` (keeps config, sessions and memory).
- The binary is replaced by renaming, so a running quack is never left with a half-written
  file (Windows renames the running exe out of the way).
- A full install replaces the defaults folder as a whole, so files removed upstream go away
  and files the user deleted come back. Turning a default off for good is done in the user
  layer (`enabled = false`), or by updating with `--binary-only`.
- Windows adds the install folder to the user `PATH`; Unix prints a hint if `bin` is not on it.

### Packages, formulas and SBOM (2026-10-25; simplified 2026-11-15)

- `scripts/package-linux.sh <target> <version>` builds `quack_<v>_<arch>.deb` (and `.rpm` where `rpmbuild` is installed), installing `/usr/bin/quack` and `/usr/share/quack/defaults`, and depending on nothing, since the binaries are static. It uses `dpkg-deb` alone, with no cargo plugin. The release's musl jobs install `rpm` and run it on tags and manual rehearsals.
- `scripts/homebrew.sh <version> SHA256SUMS` writes `quack.rb` (macOS and Linux, ARM and Intel) into the release for a tap repository. Publishing the tap is left to the maintainer.
- The publish job runs `cargo cyclonedx` (0.5.9, pinned) on `quack-cli` for all targets and attaches `quack.cdx.json` (CycloneDX 1.5; 430 components on 2026-10-25).
- `docs/enterprise.md` is written: packages, the system policy with a checked example, a company defaults bundle, the air-gapped build (run with vendored sources, an empty `CARGO_HOME` and `--offline`), and checking egress.

### Desktop GUI bundles (updated 2026-11-29)

- The release matrix builds the GUI with Cargo and hands the binary to `scripts/package-gui.sh`. On macOS and Windows, the CLI and GUI share a Cargo build per target. Linux builds stay separate: the CLI targets musl and the GUI targets glibc. Linux GUI packages are built on Ubuntu 22.04 (x64) and 24.04 (ARM64).
- Before upload, Linux checks `.deb`, `.rpm`, and tarball contents, installs the tarball, and opens a native X11 window under Xvfb. macOS installs the `.dmg` and checks the signed app bundle and target architecture. Windows runs the NSIS setup and verifies the executable, Start Menu shortcut, and selective uninstall. A manual dispatch builds all packages and assembles release metadata; only a pushed `v*` tag attests and publishes.
- The Linux tarball replaces AppImage in new releases. The Unix installer still handles older AppImages from local files and older tags. Linux GUI packages remain named `quack-gui` and install `/usr/bin/quack-gui`, distinct from the CLI's `quack` packages.
- The `publish` job generates `quack-gui.cdx.json` via `cargo cyclonedx` on `crates/quack-gui/Cargo.toml` and includes the GUI assets in `SHA256SUMS`.

### Single binary per app, installer handles `--plucked` (2026-11-15)

- Removed all `-plucked` binary builds/archives/packages/formulas (`quack-plucked*`, `quack-gui-plucked*`, `quack-plucked.rb`) from `scripts/package.sh`, `scripts/package-linux.sh`, `scripts/package-gui.sh`, and `scripts/homebrew.sh`. Each release now publishes one `quack` and one `quack-gui` build per target.
- The GUI packages do not carry a second copy of `defaults/`. A direct GUI package install or local GUI archive install uses an existing bundle or user configuration. Both apps share one on-disk `defaults/` folder, found through `quack-config`'s `default_bundle_candidates` (including the usual system paths, per-user installs, and explicit `QUACK_DEFAULTS_DIR`).
- `scripts/install.sh` and `scripts/install.ps1` apply `--plucked` / `-Plucked` directly when writing the shared `defaults/` folder (stripping `config.toml` and non-loopback `providers.d/*.toml`), and fetch `quack-<target>.{tar.gz,zip}` solely for shared `defaults/` when `--gui` / `-Gui` runs without `--binary-only` or `--archive`.

### Installer asks what to install; Linux prefers system packages (2026-11-16)

- `scripts/install.sh` now asks what to install when no `--tui`/`--gui` is given: both TUI and
  GUI (the default on a fresh install) or just one. The prompt reads the terminal directly when
  stdin is not one (`curl | sh`), and falls back to the default silently when there is no
  terminal (CI). When quack is already installed — in `$bindir`, on `PATH`, or as the `quack`/
  `quack-gui` deb/rpm package — the default is what is installed, so rerunning the script
  updates in place; `--uninstall` also defaults to what is installed and removes packages via
  `apt-get`/`dpkg` or `rpm` when they own the files (plus `/usr/share/quack` when everything is
  gone).
- On Linux the installer prefers the system packages over the self-contained archive: `.deb`
  through `apt-get install ./file` (falling back to `dpkg -i`) when apt/dpkg and root/sudo are
  there, then `.rpm` through `dnf`/`microdnf`/`yum`/`zypper`/`rpm -U`, then the `~/.local`
  archive. "latest" is resolved to a concrete tag via the GitHub API (`releases/latest`
  `tag_name`) because the package filenames carry the version; API failure or a release without
  package assets falls back to the archive path. A GUI-only package install copies the shared
  `defaults/` from the TUI archive to `/usr/share/quack/defaults`, and a stale non-package copy
  in `$bindir` (and its `.desktop` entry) is removed so one cannot shadow the other.
- Verified with an offline harness: a local HTTP "release" with fake deb/rpm/archive assets and
  stub `apt-get`/`dpkg`/`dnf`/`sudo` that only log, covering fresh/updates/both/TUI/GUI defaults,
  package selection and fallbacks, `--pkg` validation, `--uninstall` via package manager,
  `--plucked`/`--binary-only`/`--prefix`/`--archive`, macOS via a `uname` stub, and the
  interactive prompt through a pty.

- **Hardened `.deb`/`.rpm` updates (2026-11-19):** `scripts/install.sh` now detects which
  package manager (`dpkg-query` vs `rpm`) owns an existing `quack`/`quack-gui` (or legacy
  `quack-plucked`/`quack-gui-plucked`) installation and pins updates to that format without
  silently falling back to the musl tarball. `latest_tag()` resolves GitHub's `/releases/latest`
  redirect before calling the rate-limited GitHub API, and `find_pkg_in_sums` discovers the
  exact `.deb`/`.rpm` asset directly from `SHA256SUMS` (also normalizing pre-release `-` → `_`
  for RPMs) so even tag-lookup failure keeps using `.deb`/`.rpm`. Fresh installs check
  high-level managers (`apt-get` vs `dnf`/`microdnf`/`yum`/`zypper`) before bare `dpkg`/`rpm`;
  `install_deb` makes the temp `.deb` readable for `_apt` and passes an explicit file path;
  `install_rpm` uses `--no-gpg-checks` for `zypper` and `--replacepkgs` for bare `rpm -U`;
  `--pkg archive` is accepted alongside `--plucked`/`--binary-only`/`--prefix`. Covered by
  the offline harness described above. The checked-in `scripts/test_install.py` covers source installs, Linux GUI archive installs, and selective local uninstall.

### Windows MSI & Keyless Release Attestations (2026-11-26)

- **Windows MSI (`packaging/windows/quack.wxs`, `scripts/package-msi.ps1`):** `.github/workflows/release.yml` builds `quack-x86_64-pc-windows-msvc.msi` and `quack-aarch64-pc-windows-msvc.msi` on tags and on manual runs (without publishing). It pins WiX 7.0.1 for `Scope="perMachineOrUser"`, and the packaging script passes `-acceptEula wix7`. The MSI installs `quack.exe`, `LICENSE`, `NOTICE`, and a separate `DefaultsFeature` (`defaults\`) into `%ProgramFiles%\quack\` by default, or `%LOCALAPPDATA%\Programs\quack\` with `MSIINSTALLPERUSER=1`. It updates the PATH for the selected scope and supports MST transforms. Currently unsigned; `scripts/package-msi.ps1` runs `signtool.exe` automatically when `WINDOWS_SIGN_CERT_PFX` is configured.
- **Keyless Build Provenance Attestations:** `.github/workflows/release.yml`'s `publish` job requests `id-token: write` and `attestations: write` and runs `actions/attest@v4` over `dist/*`, enabling verification via `gh attestation verify` with no external signing accounts.

### Still to do

| Platform | Artifacts |
|---|---|
| macOS | notarization (deferred until Apple Developer ID / business registration) |
| Windows | Authenticode signing (deferred until code-signing certificate / business registration) |

**No self-updater** is built in. Updates come through package managers, the install scripts or the enterprise's own distribution.

### Version checks (2026-11-04)

- `quack update` asks `updates.url` for the latest version, then prints the command for this install, going by where the binary lives: `brew upgrade <formula>` under a `Cellar`, "build again" for `target/` and `.cargo/`, otherwise the install script (`{url}/download/install.sh` / `install.ps1`, passing `--plucked` / `-Plucked` when the active defaults bundle is plucked) for any `/latest` release endpoint — including `/usr/bin` `.deb`/`.rpm` installs, falling back to package-manager instructions for `/usr/bin` only when `updates.url` is not a `/latest` endpoint. It changes nothing. Replacing the binary waits for signatures and notarization: `SHA256SUMS` comes from the same place as the binary, package-managed installs shouldn't be overwritten without the installer, Windows can't overwrite a running exe, and the bundle must move with the binary.
- `updates.check = true` does the same check at most once a day in the background and sends `Event::UpdateAvailable`, which the TUI and desktop GUI show (never on by default; the GUI also offers an on-demand **Check for updates** button via `Op::CheckUpdates` / `Event::UpdateCheckResult`). The last answer is kept in `checks.json` in the cache directory, so the notice returns on each start without another request. A failed check counts as a check and stays quiet.
- The default `updates.url` is GitHub's `releases/latest`. quack reads the redirect's last path segment and doesn't follow it, so only `github.com` is contacted, with no API rate limit. A mirror can answer with the version as text instead. The URL is in `defaults/config.toml`, which `--plucked` leaves out, so plucked installs contact no outside host: `quack update` there says to set `updates.url` and prints a `help:` line with the manual update instruction for this install (including `--plucked` / `-Plucked` when the active defaults bundle is plucked).
- `quack setup` asks once, naming the hosts, whether to turn on both checks (default no; the answer is saved, so it isn't asked again). `/setup` has a Checks tab, unless there are no URLs or `network.offline` is on, and `/config` and TOML work too. `network.offline` and policy hosts block the checks ([11](11-security.md#network-egress-policy)); an administrator can also lock `updates` or `catalog`.

## Enterprise builds

Documented in [`docs/enterprise.md`](../enterprise.md) (2026-10-25). The original sketch:

```bash
git clone https://github.com/<org>/quack && cd quack
rm -rf defaults/providers.d/* defaults/mcp.d/*
cp ~/corp/providers/corp-vllm.toml defaults/providers.d/
cargo vendor > .cargo/config.toml           # air-gapped builds
cargo build --release --locked --offline \
  --no-default-features --features proto-openai-chat,lang-common
```

- A system `config.toml` with `[policy]` locks (offline, allowed providers and provider hosts, max permission mode, audit path), distributed through MDM/GPO/Ansible. `[policy.providers] hosts = ["llm.corp.example"]` guarantees no other model server is contacted, even if the bundle's files are left in place.
- Windows: an MSI (`quack-<target>.msi`) with transforms (MST) can drop the system config into `%ProgramData%\quack\`, and quack natively reads `HKLM\SOFTWARE\Policies\quack` (`SystemDir` and `PolicyToml`, built 2026-11-26) for GPO/MDM/Intune enforcement.
- Reproducible builds: `--locked`, pinned toolchain via `rust-toolchain.toml`, `SOURCE_DATE_EPOCH`.

## Licensing hygiene

- `LICENSE` (Apache-2.0) and a `NOTICE` that lists ported code: codex (Apache-2.0) for apply_patch, sandbox and execpolicy pieces; maki (MIT) for whatever we port; goose (Apache-2.0).
- Ported files keep their original copyright header and add ours.
- `cargo-deny` allowlist: Apache-2.0, MIT, BSD-2/3, ISC, Zlib, Unicode-3.0, CDLA-Permissive-2.0, and MPL-2.0 (file-level weak copyleft; unmodified crates permitted in distributed binaries). **No** GPL/AGPL in the dependency graph, so enterprises can redistribute.
- Default profiles: provenance field required, permissive sources only ([03](03-model-profiles.md)).
- Tokenizer files bundled in defaults: each one keeps its model's licence file alongside it. If redistribution isn't allowed, it is not bundled and `quack tokenizer fetch` is documented instead.

## Open questions

- Should we publish to crates.io (`cargo install quack`)? That gives a binary without a
  defaults bundle. Defaults would then come from `install.sh` or `quack setup --download-defaults`
  (opt-in, blocked offline).
