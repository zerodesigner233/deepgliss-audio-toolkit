param(
    [string]$TargetDir = "target/release"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

Write-Host "Building release binary..."
cargo build --release -p slide-app
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null

$exe = Join-Path $root (Join-Path $TargetDir "slide-app.exe")
if (Test-Path $exe) {
    Copy-Item -Force $exe (Join-Path $dist "slide-app.exe")
} else {
    $fallback = Join-Path $root (Join-Path $TargetDir "slide-app")
    if (Test-Path $fallback) {
        Copy-Item -Force $fallback (Join-Path $dist "slide-app")
    } else {
        throw "Built binary not found in $TargetDir"
    }
}

$configSrc = Join-Path $root "config"
if (Test-Path $configSrc) {
    $configDst = Join-Path $dist "config"
    New-Item -ItemType Directory -Force -Path $configDst | Out-Null
    Copy-Item -Force -Recurse (Join-Path $configSrc "*") $configDst
}

$readme = Join-Path $root "README.md"
if (Test-Path $readme) {
    Copy-Item -Force $readme (Join-Path $dist "README.md")
}

Write-Host "Release copied to: $dist"
