# Builds the Windows release binaries and the Inno Setup installer.
# Output: dist\windows\NearMount-Setup-<Version>.exe
param(
    [string]$Version = "0.1.2"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $env:RUSTC) {
    $rustc = Get-ChildItem (Join-Path $env:USERPROFILE ".rustup\toolchains") -Filter "rustc.exe" -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -like "*pc-windows-msvc*" } | Select-Object -First 1
    if ($rustc) { $env:RUSTC = $rustc.FullName }
}
if (-not $env:LIBCLANG_PATH) {
    $llvm = Join-Path ${env:ProgramFiles} "LLVM\bin"
    if (Test-Path $llvm) { $env:LIBCLANG_PATH = $llvm }
}

$winrsTarget = if ($env:WINRS_TARGET_DIR) { $env:WINRS_TARGET_DIR } else { Join-Path $env:TEMP "NearMount\winrs-target" }

Write-Host "Building NearMount (Windows)..."
Push-Location (Join-Path $root "rust\ui-winrs")
try {
    $env:CARGO_TARGET_DIR = $winrsTarget
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    cargo build --release
    $code = $LASTEXITCODE
    $ErrorActionPreference = $prevEap
    if ($code -ne 0) { throw "ui-winrs release build failed" }
} finally { Pop-Location }

$staging = Join-Path $root "dist\staging-win"
New-Item -ItemType Directory -Force -Path $staging | Out-Null
Remove-Item (Join-Path $staging "dc-discovery-service.exe") -Force -ErrorAction SilentlyContinue
Remove-Item (Join-Path $staging "NearMountDiscovery.exe") -Force -ErrorAction SilentlyContinue
Copy-Item (Join-Path $winrsTarget "release\ui-winrs.exe") (Join-Path $staging "NearMount.exe") -Force

$iscc = $env:NEARMOUNT_ISCC
if (-not $iscc) {
    foreach ($cand in @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "${env:ProgramFiles}\Inno Setup 6\ISCC.exe")) {
        if ($cand -and (Test-Path $cand)) { $iscc = $cand; break }
    }
}
if (-not $iscc) { throw "Inno Setup 6 compiler not found; install Inno Setup 6 or set NEARMOUNT_ISCC." }

Write-Host "Compiling installer..."
$dokanDir = Join-Path $root "installer\third_party\dokan"
$dokanMsi = Join-Path $dokanDir "Dokan_x64.msi"
$dokanUrl = "https://github.com/dokan-dev/dokany/releases/download/v2.3.1.1000/Dokan_x64.msi"
$dokanHash = "69ff8cb37bfec3a75921c85ffd1c6370b50a9ec4ecef2cf3a009d488dcbf5465"
$dokanValid = $false
if (Test-Path $dokanMsi) {
    $actual = (Get-FileHash $dokanMsi -Algorithm SHA256).Hash.ToLower()
    $dokanValid = $actual -eq $dokanHash
}
if (-not $dokanValid) {
    New-Item -ItemType Directory -Force -Path $dokanDir | Out-Null
    Write-Host "Downloading official Dokan 2 MSI..."
    Invoke-WebRequest -Uri $dokanUrl -OutFile $dokanMsi -UseBasicParsing
    $actual = (Get-FileHash $dokanMsi -Algorithm SHA256).Hash.ToLower()
    if ($actual -ne $dokanHash) {
        Remove-Item $dokanMsi -Force -ErrorAction SilentlyContinue
        throw "Dokan MSI hash mismatch: $actual"
    }
}
$signature = Get-AuthenticodeSignature $dokanMsi
if ($signature.Status -ne "Valid") {
    throw "Dokan MSI signature is not valid: $($signature.StatusMessage)"
}

& $iscc "/DNearMountVersion=$Version" "/DSourceDir=$staging" (Join-Path $root "installer\nearmount.iss")
if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed" }

$output = Join-Path $root "dist\windows\NearMount-Setup-$Version.exe"
if (-not (Test-Path $output)) { throw "Installer was not produced: $output" }
Get-Item $output | Select-Object FullName, Length, LastWriteTime

