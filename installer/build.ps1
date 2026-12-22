# Builds target\installer\rustfinder-setup.exe.
# Needs Rust and Inno Setup (winget install JRSoftware.InnoSetup).
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$out = Join-Path $root 'target\installer'

$iscc = @("$env:LOCALAPPDATA\Programs",${env:ProgramFiles(x86)}, $env:ProgramFiles) |
    ForEach-Object { Get-ChildItem (Join-Path $_ 'Inno Setup*\ISCC.exe') -ErrorAction SilentlyContinue } |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $iscc) { throw 'Inno Setup not found. Install it with: winget install JRSoftware.InnoSetup' }

$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
if (-not $version) { throw 'No version in Cargo.toml' }

# Rust puts the paths of source files into the program. Shorten them, so that
# the name of whoever builds the installer is not in there.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$before = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$env:USERPROFILE=home"
    "--remap-path-prefix=$cargoHome=cargo"
    "--remap-path-prefix=$root=rustfinder"
) -join [char]0x1f
Push-Location $root
try {
    # Carry a new version number over to Cargo.lock. Dependencies stay as they are.
    cargo update --workspace --quiet
    if ($LASTEXITCODE) { throw 'cargo update failed' }
    # A folder of its own: a rustfinder that runs from target\release is in use.
    cargo build --release --locked --target-dir $out
    if ($LASTEXITCODE) { throw 'cargo build failed' }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $before
}

$exe = Join-Path $out 'release\rustfinder.exe'
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($exe))
if ($text.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw "$exe contains the path $env:USERPROFILE"
}

& $iscc /Q "/DVersion=$version" "/DExe=$exe" "/O$out" (Join-Path $PSScriptRoot 'rustfinder.iss')
if ($LASTEXITCODE) { throw 'Inno Setup failed' }
"Built $out\rustfinder-setup.exe (version $version)"
