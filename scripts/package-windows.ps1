# Builds Braid in release mode and writes, into dist\:
#   braid-<version>-windows-<arch>.zip          portable build
#   Braid-<version>-windows-<arch>-setup.exe    installer (needs Inno Setup 6: iscc.exe on PATH)
# <arch> is x86_64 or arm64, matching the machine this runs on.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $arch = "arm64"; $allowed = "arm64" } else { $arch = "x86_64"; $allowed = "x64compatible" }

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

New-Item -ItemType Directory -Force dist | Out-Null
$name = "braid-$version-windows-$arch"
$stage = Join-Path ([System.IO.Path]::GetTempPath()) $name
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null
Copy-Item target\release\braid.exe, LICENSE, THIRD-PARTY-LICENSES.md, README.md $stage
Remove-Item "dist\$name.zip" -ErrorAction SilentlyContinue
Compress-Archive -Path "$stage\*" -DestinationPath "dist\$name.zip"

if (Get-Command iscc -ErrorAction SilentlyContinue) {
  iscc /Qp "/DAppVersion=$version" "/DArchName=$arch" "/DArchAllowed=$allowed" packaging\windows\braid.iss
  if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
} else {
  Write-Warning "iscc.exe not found - skipped the installer (install Inno Setup 6 to build it)."
}
Get-ChildItem dist | Where-Object { $_.Name -like "*$version*windows*" } | Format-Table Name, Length
