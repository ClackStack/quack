# Install quack (TUI and desktop GUI) on Windows.
#
#   irm https://quack.clackstack.dev/install.ps1 | iex
#   & ([scriptblock]::Create((irm .../install.ps1))) -Tui
#   & ([scriptblock]::Create((irm .../install.ps1))) -Gui
#   & ([scriptblock]::Create((irm .../install.ps1))) -Plucked
#
# By default this installs BOTH the TUI (`quack.exe`) and desktop GUI (`quack-gui`),
# which are separate apps that share your config, sessions, memory notes and prompt
# history. Pass -Tui or -Gui to install only one. -Plucked installs the bundle without
# hosted-service provider files (OpenRouter, Claude, OpenAI, ...), for setups with their
# own provider. -BinaryOnly updates the selected binaries and leaves installed defaults alone.
#
# A full install replaces the defaults folder, so files you deleted from it come back.
# To turn a default off for good, override it in your own config instead (for example
# `enabled = false` in %APPDATA%\quack\providers.d\<id>.toml), or update with -BinaryOnly.
[CmdletBinding()]
param(
    # Install only the terminal UI (quack.exe) and its defaults bundle.
    [Alias('Cli')]
    [switch]$Tui,
    # Install only the desktop GUI (quack-gui). (Default with neither switch: install both.)
    [switch]$Gui,
    # Leave out the provider files for hosted services; everything else is installed.
    [switch]$Plucked,
    # Restore hosted-service provider files and config.toml when updating a plucked install.
    [Alias('NoPlucked')]
    [switch]$Full,
    # Install or update only the selected binaries; existing defaults are left as they are.
    [switch]$BinaryOnly,
    # Install folder; quack.exe and defaults\ go directly in it. A custom prefix also places the GUI here.
    [string]$Prefix = $(if ($env:QUACK_INSTALL_PREFIX) { $env:QUACK_INSTALL_PREFIX } else { Join-Path $env:LOCALAPPDATA 'Programs\quack' }),
    # A release tag such as v0.2.0; the latest release by default.
    [string]$Version = 'latest',
    # Install from a downloaded quack-*.zip (TUI) or quack-gui-*-setup.exe (GUI, no defaults).
    [string]$Archive,
    # Build with cargo from this checkout and install that.
    [string]$FromSource,
    # Remove the selected component(s) (both TUI and GUI by default); config, sessions and memory stay.
    [switch]$Uninstall
)
$ErrorActionPreference = 'Stop'
$repo = 'ClackStack/quack'
function Say($m) { Write-Host "quack: $m" }

$usePlucked = $Plucked.IsPresent
$explicitTui = $Tui.IsPresent
$explicitGui = $Gui.IsPresent
$wantTui = $explicitTui
$wantGui = $explicitGui
if (-not $wantTui -and -not $wantGui) {
    if ($Archive) {
        if ($Archive -like '*.exe' -or $Archive -like '*.msi') { $wantGui = $true }
        else { $wantTui = $true }
    } else {
        $wantTui = $true
        $wantGui = $true
    }
}

$Prefix = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Prefix)
$defaultPrefix = Join-Path $env:LOCALAPPDATA 'Programs\quack'
$customPrefix = $Prefix.TrimEnd('\') -ne $defaultPrefix.TrimEnd('\')
$exe = Join-Path $Prefix 'quack.exe'
$srcGuiExe = Join-Path $Prefix 'quack-gui.exe'
$defaults = Join-Path $Prefix 'defaults'
$programs = [Environment]::GetFolderPath('Programs')
$sourceShortcut = if ($programs) { Join-Path $programs 'Quack (source).lnk' }
function Get-GuiInstallDir {
    $entry = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\quack' `
        -Name InstallLocation -ErrorAction SilentlyContinue
    if ($entry.InstallLocation) { return $entry.InstallLocation.Trim('"') }
    return (Join-Path $env:LOCALAPPDATA 'quack')
}
$nsisDir = Get-GuiInstallDir
$nsisGuiExe = Join-Path $nsisDir 'quack-gui.exe'
$nsisUninst = Join-Path $nsisDir 'uninstall.exe'

function Set-UserPath([string]$dir, [bool]$add) {
    $cur = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($cur -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $dir.TrimEnd('\')) })
    if ($add) { $parts += $dir }
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

if ($Uninstall) {
    if ($wantTui) {
        Remove-Item -Force -ErrorAction SilentlyContinue $exe, "$exe.old"
        Say "removed $exe"
    }
    if ($wantGui) {
        Remove-Item -Force -ErrorAction SilentlyContinue $srcGuiExe, "$srcGuiExe.old"
        if ($sourceShortcut -and (Test-Path $sourceShortcut)) {
            $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($sourceShortcut)
            if ($shortcut.TargetPath -eq $srcGuiExe) { Remove-Item -LiteralPath $sourceShortcut }
        }
        if (Test-Path $nsisUninst) {
            Say "uninstalling desktop GUI ($nsisUninst)"
            $p = Start-Process -FilePath $nsisUninst -ArgumentList '/S' -Wait -PassThru
            if ($p.ExitCode -ne 0) { Say "note: GUI uninstaller exited with code $($p.ExitCode)" }
        }
        if (-not (Test-Path $exe) -or ($nsisDir.TrimEnd('\') -ne $Prefix.TrimEnd('\'))) {
            Set-UserPath $nsisDir $false
        }
        Say "removed desktop GUI"
    }
    if (-not (Test-Path $exe) -and -not (Test-Path $srcGuiExe) -and -not (Test-Path $nsisGuiExe)) {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $defaults
        Set-UserPath $Prefix $false
        if ((Test-Path $Prefix) -and -not (Get-ChildItem $Prefix)) { Remove-Item $Prefix }
        Say "removed $defaults"
    }
    return
}

# The defaults bundle without the provider files whose base_url is not on this machine,
# as scripts/copy-defaults.sh --plucked builds it for the release archives.
function Test-HostedProvider([System.IO.FileInfo]$f) {
    $m = Select-String -Path $f.FullName -Pattern '^base_url *= *"[a-z]*://([^/:"]*)' | Select-Object -First 1
    $host_ = if ($m) { $m.Matches[0].Groups[1].Value } else { '' }
    return -not ($host_ -like '127.*' -or $host_ -eq 'localhost' -or $host_ -eq '[::1]')
}

function Test-DefaultsPlucked([string]$dir) {
    if (-not (Test-Path $dir -PathType Container)) { return $false }
    $hasBundle = (Test-Path (Join-Path $dir 'profiles.d') -PathType Container) -or
                 (Test-Path (Join-Path $dir 'providers.d') -PathType Container) -or
                 (Test-Path (Join-Path $dir 'catalog.json') -PathType Leaf)
    if (-not $hasBundle) { return $false }
    if (Test-Path (Join-Path $dir 'config.toml') -PathType Leaf) { return $false }
    foreach ($f in Get-ChildItem (Join-Path $dir 'providers.d') -Filter *.toml -ErrorAction SilentlyContinue) {
        if (Test-HostedProvider $f) { return $false }
    }
    return $true
}

function Copy-PluckedDefaults([string]$from, [string]$to) {
    Copy-Item -Recurse $from $to
    Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $to 'config.toml')
    foreach ($f in Get-ChildItem (Join-Path $to 'providers.d') -Filter *.toml -ErrorAction SilentlyContinue) {
        if (Test-HostedProvider $f) {
            Remove-Item -Force $f.FullName
        }
    }
}

function Verify-Checksum([string]$sumsFile, [string]$filePath, [string]$assetName) {
    $line = Get-Content $sumsFile | Where-Object { $_ -match "^([0-9a-f]{64}) +\*?$([regex]::Escape($assetName))$" } | Select-Object -First 1
    if (-not $line) { throw "$assetName is not listed in SHA256SUMS" }
    $want = ($line -split ' ')[0]
    $got = (Get-FileHash -Algorithm SHA256 $filePath).Hash.ToLower()
    if ($want -ne $got) { throw "checksum mismatch for $assetName" }
}

function Install-ExeSafe([string]$src, [string]$dest) {
    Remove-Item -Force -ErrorAction SilentlyContinue "$dest.old"
    if (Test-Path $dest) { Move-Item -Force $dest "$dest.old" }
    Copy-Item $src $dest
    Remove-Item -Force -ErrorAction SilentlyContinue "$dest.old"
    Say "installed $dest"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("quack-install-" + [guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
    $newTuiBin = $null
    $newGuiBin = $null
    $newDefaults = $null
    $guiSetup = $null
    $tuiArchive = $null

    if ($FromSource) {
        if (-not (Test-Path (Join-Path $FromSource 'Cargo.toml'))) { throw "$FromSource is not a quack checkout" }
        $FromSource = (Resolve-Path -LiteralPath $FromSource).Path
        $cargoTarget = if ($env:CARGO_TARGET_DIR) {
            if ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) { $env:CARGO_TARGET_DIR } else { Join-Path $FromSource $env:CARGO_TARGET_DIR }
        } else {
            Join-Path $FromSource 'target'
        }
        Say "building from $FromSource"
        $cargoArgs = @('build', '--release', '--locked')
        if ($wantTui) { $cargoArgs += '-p', 'quack-cli' }
        if ($wantGui) { $cargoArgs += '-p', 'quack-gui' }
        if ($env:CARGO_BUILD_TARGET) {
            $cargoArgs += '--target', $env:CARGO_BUILD_TARGET
            $cargoTarget = Join-Path $cargoTarget $env:CARGO_BUILD_TARGET
        }
        Push-Location $FromSource
        try {
            cargo @cargoArgs
            if ($LASTEXITCODE) { throw 'source build failed' }
        } finally { Pop-Location }
        if ($wantTui) { $newTuiBin = Join-Path $cargoTarget 'release\quack.exe' }
        if ($wantGui) { $newGuiBin = Join-Path $cargoTarget 'release\quack-gui.exe' }

        if ($wantTui -or $wantGui) {
            $newDefaults = Join-Path $FromSource 'defaults'
        }
    } else {
        if ($Archive) {
            if (-not (Test-Path $Archive)) { throw "no such archive: $Archive" }
            if ($Archive -like '*.exe') {
                if ($explicitTui) { throw "$Archive is a GUI setup installer; pass -Gui or use a .zip for -Tui" }
                $wantTui = $false
                $wantGui = $true
                $guiSetup = $Archive
            } else {
                if ($explicitGui) { throw "$Archive is a TUI archive; pass -Tui or use a -setup.exe for -Gui" }
                $wantTui = $true
                $wantGui = $false
                $tuiArchive = $Archive
            }
        } else {
            $arch = switch ($env:PROCESSOR_ARCHITECTURE) {
                'AMD64' { 'x86_64' } 'ARM64' { 'aarch64' }
                default { throw "unsupported CPU $env:PROCESSOR_ARCHITECTURE" }
            }
            $base = if ($Version -eq 'latest') { "https://github.com/$repo/releases/latest/download" }
                    else { "https://github.com/$repo/releases/download/$Version" }
            $ProgressPreference = 'SilentlyContinue'
            $sumsPath = Join-Path $tmp 'SHA256SUMS'
            Invoke-WebRequest -UseBasicParsing "$base/SHA256SUMS" -OutFile $sumsPath

            if ($wantTui -or -not $BinaryOnly) {
                $tuiName = "quack-$arch-pc-windows-msvc.zip"
                $tuiPath = Join-Path $tmp $tuiName
                if ($wantTui) { Say "downloading $tuiName ($Version)" }
                else { Say "downloading $tuiName ($Version, for shared defaults)" }
                Invoke-WebRequest -UseBasicParsing "$base/$tuiName" -OutFile $tuiPath
                Verify-Checksum $sumsPath $tuiPath $tuiName
                $tuiArchive = $tuiPath
            }
            if ($wantGui) {
                $guiName = "quack-gui-$arch-pc-windows-msvc-setup.exe"
                $guiPath = Join-Path $tmp $guiName
                Say "downloading $guiName ($Version)"
                Invoke-WebRequest -UseBasicParsing "$base/$guiName" -OutFile $guiPath
                Verify-Checksum $sumsPath $guiPath $guiName
                $guiSetup = $guiPath
            }
        }

        if ($tuiArchive) {
            $x = Join-Path $tmp 'x'
            Expand-Archive -Path $tuiArchive -DestinationPath $x
            $top = Get-ChildItem -Directory $x | Select-Object -First 1
            if (-not $top -or -not (Test-Path (Join-Path $top.FullName 'quack.exe'))) { throw "$tuiArchive does not look like a quack archive" }
            if ($wantTui) { $newTuiBin = Join-Path $top.FullName 'quack.exe' }
            $d = Join-Path $top.FullName 'defaults'
            if (Test-Path $d) { $newDefaults = $d }
        }
    }

    if ($guiSetup -and $customPrefix -and (Test-Path $nsisGuiExe) -and ($nsisDir.TrimEnd('\') -ne $Prefix.TrimEnd('\'))) {
        throw "the desktop GUI is already installed in $nsisDir; uninstall that copy before changing -Prefix"
    }
    if ($wantTui -or $newGuiBin) {
        New-Item -ItemType Directory -Force $Prefix | Out-Null
    }
    if ($wantTui) {
        Install-ExeSafe $newTuiBin $exe
    }

    if ($wantTui -or $wantGui) {
        $usePlucked = $Plucked.IsPresent
        if (-not $usePlucked -and -not $Full -and -not $BinaryOnly -and (Test-DefaultsPlucked $defaults)) {
            $usePlucked = $true
            Say 'existing installation is plucked; keeping hosted providers omitted (pass -Full to include them)'
        }
        # The defaults: replaced as a whole, so files removed upstream disappear too.
        if ($BinaryOnly) {
            if (Test-Path $defaults) { Say "left the defaults in $defaults as they are (-BinaryOnly)" }
            else { Say 'no defaults installed (-BinaryOnly): add providers with `quack setup` or your own files' }
        } elseif (-not $newDefaults) {
            if ($usePlucked) {
                Say "warning: this archive has no defaults bundle, so -Plucked had nothing to filter; left $defaults as it is"
            } else {
                Say "this archive has no defaults bundle; left $defaults as it is"
            }
        } else {
            New-Item -ItemType Directory -Force (Split-Path -Parent $defaults) | Out-Null
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue "$defaults.new"
            if ($usePlucked) {
                Copy-PluckedDefaults $newDefaults "$defaults.new"
            } else {
                Copy-Item -Recurse $newDefaults "$defaults.new"
            }
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $defaults
            Move-Item "$defaults.new" $defaults
            $legacyNsisDir = Join-Path $env:LOCALAPPDATA 'quack'
            if (-not $customPrefix -and ($nsisDir.TrimEnd('\') -eq $legacyNsisDir.TrimEnd('\'))) {
                Remove-Item -Recurse -Force -ErrorAction SilentlyContinue (Join-Path $legacyNsisDir 'defaults')
            }
            if ($usePlucked) {
                Say "installed plucked defaults in $defaults (hosted providers left out)"
            } else {
                Say "installed the defaults in $defaults"
            }
        }
    }

    if ($wantTui -or $newGuiBin) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not (($userPath -split ';') | Where-Object { $_.TrimEnd('\') -eq $Prefix.TrimEnd('\') })) {
            Set-UserPath $Prefix $true
            Say "added $Prefix to your PATH; open a new terminal to use it"
        }
    }

    if ($wantGui) {
        if ($guiSetup) {
            Say "installing desktop GUI ($guiSetup)"
            # NSIS requires /D= last, with no quotes even when the path contains spaces.
            $setupArgs = if ($customPrefix) { "/S /D=$Prefix" } else { '/S' }
            $proc = Start-Process -FilePath $guiSetup -ArgumentList $setupArgs -Wait -PassThru
            if ($proc.ExitCode -ne 0) { throw "GUI installer exited with code $($proc.ExitCode)" }
            $nsisDir = Get-GuiInstallDir
            if (-not (Test-Path (Join-Path $nsisDir 'quack-gui.exe'))) { throw "GUI installer did not place quack-gui.exe in $nsisDir" }
            $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
            if (-not (($userPath -split ';') | Where-Object { $_.TrimEnd('\') -eq $nsisDir.TrimEnd('\') })) {
                Set-UserPath $nsisDir $true
                Say "added $nsisDir to your PATH for quack-gui"
            }
            Say "installed desktop GUI (Start Menu / $nsisDir)"
        } elseif ($newGuiBin) {
            Install-ExeSafe $newGuiBin $srcGuiExe
            if ($sourceShortcut) {
                $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($sourceShortcut)
                $shortcut.TargetPath = $srcGuiExe
                $shortcut.Save()
                Say "installed Start Menu shortcut $sourceShortcut"
            }
        }
    }

    if ($wantTui -and $wantGui) {
        Say 'installed both TUI (`quack`) and GUI (`quack-gui`); both share one config, sessions and memory'
    } elseif ($wantGui) {
        Say 'installed the desktop GUI only (`quack-gui`); re-run without -Gui anytime to add `quack`'
    } else {
        Say 'installed the TUI only (`quack`); re-run without -Tui anytime to add the desktop GUI'
    }

    if ($usePlucked) { Say 'no hosted services are set up (-Plucked): add your server with `quack setup` or in Settings' }
    elseif ($wantTui) { Say 'run `quack setup` to pick a model, then `quack` or `quack-gui`' }
    else { Say 'open Quack (or run `quack-gui`) to get started' }
} finally {
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}
