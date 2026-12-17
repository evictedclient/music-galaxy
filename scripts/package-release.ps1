param(
    [string]$Version = "v0.1.0"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exe = Join-Path $root "target/release/music-galaxy.exe"
if (-not (Test-Path $exe)) {
    throw "Release binary not found at $exe. Run: cargo build --release -p galaxy-app --locked"
}

$name = "music-galaxy-$Version-windows-x64"
$stage = Join-Path $root "dist/$name"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $root "dist") | Out-Null

Copy-Item $exe (Join-Path $stage "music-galaxy.exe")
Copy-Item (Join-Path $root "README.md") $stage
Copy-Item (Join-Path $root "LICENSE") $stage
Copy-Item (Join-Path $root "assets/brand/icon.png") (Join-Path $stage "icon.png")
Copy-Item (Join-Path $root "assets/fonts/OFL-Barlow.txt") $stage
Copy-Item (Join-Path $root "assets/fonts/OFL-InstrumentSerif.txt") $stage
Copy-Item (Join-Path $root "docs/ARCHITECTURE.md") (Join-Path $stage "ARCHITECTURE.md")
Copy-Item (Join-Path $root "docs/screenshots/universe.jpg") (Join-Path $stage "universe.jpg")

$zip = Join-Path $root "dist/$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal

$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
Set-Content -Path (Join-Path $root "dist/SHA256SUMS.txt") -Value "$hash  $name.zip" -Encoding ascii
Write-Output "Packaged $zip"
Write-Output "SHA256 $hash"
