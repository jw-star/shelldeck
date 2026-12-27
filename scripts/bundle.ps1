# Builds target\ShellDeck-<version>-windows.zip with a single ShellDeck.exe.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\bundle.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

# Stated here, so the output is in the same place on every machine.
$target = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
cargo build --release --target $target
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$folder = 'target\windows'
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item "target\$target\release\shelldeck.exe" "$folder\ShellDeck.exe" -Force

$archive = "target\ShellDeck-$version-windows.zip"
Compress-Archive -Path "$folder\ShellDeck.exe" -DestinationPath $archive -Force
Write-Output $archive
