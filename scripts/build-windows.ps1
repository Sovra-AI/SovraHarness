# Build Sovra from source on 64-bit Windows with one command (PowerShell).
#
#   From a checkout:   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#   On a new computer: irm https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-windows.ps1 | iex
#
# Installs what is missing (Git, Visual Studio C++ build tools, Rust) with winget,
# downloads the source if needed, builds the release app and prints where it is.
# Safe to run again.
$ErrorActionPreference = 'Stop'

$RepoUrl = 'https://github.com/Sovra-AI/SovraHarness.git'
$Checkout = if ($env:SOVRA_SOURCE_DIR) { $env:SOVRA_SOURCE_DIR } else { Join-Path $HOME 'SovraHarness' }

function Say($Text) { Write-Host "`n==> $Text" }
function Fail($Text) { Write-Host "`nSovra could not be built: $Text" -ForegroundColor Red; exit 1 }
function Refresh-Path {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
        [Environment]::GetEnvironmentVariable('Path', 'User') + ";$HOME\.cargo\bin"
}

if (-not [Environment]::Is64BitOperatingSystem) { Fail 'Sovra builds for 64-bit Windows.' }
if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
    Fail "winget is missing. Install 'App Installer' from the Microsoft Store, then run this again."
}

function Install-IfMissing($Command, $Id, $Name, $Extra = @()) {
    if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) {
        Say "Installing $Name"
        winget install --id $Id -e --accept-source-agreements --accept-package-agreements @Extra
        Refresh-Path
    }
}

Install-IfMissing git 'Git.Git' 'Git'

# The MSVC linker and Windows SDK. vswhere finds an existing install.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasTools = (Test-Path $vswhere) -and
    (& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
if (-not $hasTools) {
    Say 'Installing Visual Studio C++ build tools (large; Windows may ask for permission)'
    winget install --id Microsoft.VisualStudio.2022.BuildTools -e --accept-source-agreements --accept-package-agreements `
        --override '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and -not (Test-Path "$HOME\.cargo\bin\cargo.exe")) {
    Say 'Installing Rust'
    winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements
}
Refresh-Path

# Run from inside a checkout when there is one; otherwise use (or download) $Checkout.
$Root = $Checkout
if ($PSScriptRoot) {
    $parent = Split-Path $PSScriptRoot -Parent
    if ((Test-Path "$parent\Cargo.toml") -and (Select-String -Path "$parent\Cargo.toml" -Pattern 'sovra-app' -Quiet)) {
        $Root = $parent
    }
}
if (-not (Test-Path "$Root\Cargo.toml")) {
    Say "Downloading the Sovra source to $Root"
    git clone --depth 1 $RepoUrl $Root
    if ($LASTEXITCODE -ne 0) { Fail 'the source could not be downloaded.' }
} elseif ($Root -eq $Checkout -and -not (git -C $Root status --porcelain)) {
    Say "Updating the Sovra source in $Root"
    git -C $Root pull --ff-only
}

Set-Location $Root
Say 'Installing the Rust version Sovra uses'
$channel = (Select-String -Path rust-toolchain.toml -Pattern '^channel = "(.+)"').Matches.Groups[1].Value
rustup toolchain install $channel --profile minimal --target wasm32-unknown-unknown
if ($LASTEXITCODE -ne 0) { Fail 'Rust could not be installed.' }
Say 'Downloading the built-in search helper (optional)'
cargo xtask fetch-embedder
if ($LASTEXITCODE -ne 0) {
    Say "Skipped: Sovra still works, but search by meaning is off. Run 'cargo xtask fetch-embedder' later."
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
Say "Building Sovra $version. The first build takes 20-60 minutes."
cargo build --release --locked -p sovra-app
if ($LASTEXITCODE -ne 0) { Fail 'the build stopped with an error (shown above).' }

$app = Join-Path $Root 'target\release\sovra.exe'
if (-not (Test-Path $app)) { Fail "the build finished but $app is missing." }
Say 'Done. Start Sovra with:'
Write-Host "    $app`n"
