# Builds FeatherSetup.exe: Feather's installer, with feather.exe packed inside.
#   .\make-installer.ps1
# Needs Rust and the Visual Studio C++ Build Tools (see README). The result is in this folder.

Set-Location $PSScriptRoot

# Programs record the source file paths of their libraries (for internal error messages).
# Rewrite them, so the files you share don't contain your user name or folder names.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$HOME=~",
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$PSScriptRoot=feather"
) -join [char]0x1f

# cargo prints its progress on stderr, so only its exit code tells whether the build worked.
cargo build --release
if ($LASTEXITCODE -ne 0) { Write-Error 'cargo build failed'; exit 1 }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$setup = Join-Path $target 'release\feather-setup.exe'
$app = Join-Path $target 'release\feather.exe'
$out = Join-Path $PSScriptRoot 'FeatherSetup.exe'

# feather-setup.exe packs itself and feather.exe into one file, with a checksum it verifies on install.
$p = Start-Process -FilePath $setup -ArgumentList '--pack', "`"$setup`"", "`"$app`"", "`"$out`"" -Wait -PassThru -ErrorAction Stop
if ($p.ExitCode -ne 0) { Write-Error "packing failed (exit code $($p.ExitCode))"; exit 1 }

Write-Host ('Built {0} ({1:N1} MB)' -f $out, ((Get-Item $out).Length / 1MB))
