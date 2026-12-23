<#
    Builds File Labs and wraps it in an installer.

    Output: dist\FileLabs-<version>-setup.exe

    The version comes from Cargo.toml alone, so a release is bumped in exactly one place.
#>
[CmdletBinding()]
param([switch]$SkipInstaller)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
# Signs with the studio's certificate; a checkout without the tools folder beside it builds unsigned.
$sign = "$(Split-Path (Split-Path $root))\tools\sign.ps1"; if (Test-Path $sign) { . $sign } else { $innoSign = @(); function Set-Signature { } }
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "File Labs $version" -ForegroundColor Cyan

Push-Location $root
try { cargo build --profile dist; if ($LASTEXITCODE -ne 0) { throw "cargo build failed" } } finally { Pop-Location }
$exe = Join-Path $root 'target\dist\FileLabs.exe'
Set-Signature $exe
Write-Host ("  built: {0:N1} MB" -f ((Get-Item $exe).Length / 1MB)) -ForegroundColor DarkGray

if ($SkipInstaller) { return }

$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "ISCC.exe not found - install Inno Setup 6" }

& $iscc @innoSign "/DAppVersion=$version" (Join-Path $root 'installer\FileLabs.iss') /Q
if ($LASTEXITCODE -ne 0) { throw "installer failed" }

$setup = Join-Path $root "dist\FileLabs-$version-setup.exe"
Write-Host ("  installer: {0} ({1:N1} MB)" -f $setup, ((Get-Item $setup).Length / 1MB)) -ForegroundColor Green
