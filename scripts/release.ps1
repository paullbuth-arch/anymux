# Local release packaging for the current host.
# Usage: pwsh -NoProfile -File scripts/release.ps1 [-SkipUi]
param(
    [switch]$SkipUi
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $SkipUi) {
    Push-Location ui
    try {
        npm ci
        if ($LASTEXITCODE -ne 0) { throw 'npm ci failed' }
        npm run build
        if ($LASTEXITCODE -ne 0) { throw 'npm run build failed' }
    } finally {
        Pop-Location
    }
}

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$hostOs = if ($IsWindows) { 'windows' } elseif ($IsMacOS) { 'macos' } else { 'linux' }
$arch = switch ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture) {
    'X64' { 'x86_64' }
    'Arm64' { 'aarch64' }
    default { 'x86_64' }
}
$exe = if ($IsWindows) { 'anymux.exe' } else { 'anymux' }
$name = "anymux-v$version-$arch-$hostOs"
$outDir = Join-Path $root "dist/$name"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
Copy-Item "target/release/$exe" $outDir
Copy-Item README.md, LICENSE, CHANGELOG.md $outDir

if ($IsWindows) {
    $gz = Join-Path $root "dist/$name.tar.gz"
    Remove-Item $gz -ErrorAction SilentlyContinue
    tar -czf $gz -C (Join-Path $root 'dist') $name
    $asset = $gz
} else {
    $asset = Join-Path $root "dist/$name.tar.gz"
    tar -czf $asset -C (Join-Path $root 'dist') $name
}
$hash = (Get-FileHash -Algorithm SHA256 $asset).Hash.ToLower()
Set-Content -Path "$asset.sha256" -Value "$hash  $(Split-Path -Leaf $asset)" -NoNewline
Write-Output "[OK] $asset"
