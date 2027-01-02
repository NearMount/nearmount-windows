param([string]$Version = "0.1.2")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$platform = "windows"
$fileName = "NearMount-Setup-$Version.exe"
$src = Join-Path $root "dist\$platform\$fileName"
if (-not (Test-Path $src)) { throw "Release artifact missing: $src" }
$releaseDir = Join-Path $root "public\releases\$Version"
$platDir = Join-Path $releaseDir $platform
$licDir = Join-Path $releaseDir "licenses"
foreach ($d in @($platDir, $licDir, (Join-Path $root "public\latest"))) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
$dst = Join-Path $platDir $fileName
Copy-Item $src $dst -Force
Copy-Item (Join-Path $root "LICENSE") (Join-Path $licDir "LICENSE.txt") -Force
$hash = (Get-FileHash $dst -Algorithm SHA256).Hash.ToLowerInvariant()
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $platDir "SHA256SUMS.txt"), "$hash  $fileName`n", $utf8)
$notes = Join-Path $releaseDir "RELEASE_NOTES.md"
if (-not (Test-Path $notes)) { [System.IO.File]::WriteAllText($notes, "# NearMount $Version`n`n", $utf8) }
$manifest = [ordered]@{
  schema = 1; product = "NearMount"; version = $Version; platform = $platform
  license = "MIT"
  copyright = "Copyright (c) 2027 Metin Alt" + [char]0x0131 + "karde" + [char]0x015F
  repository = "https://github.com/NearMount/nearmount-windows"
  artifact = [ordered]@{ path = "releases/$Version/$platform/$fileName"; sha256 = $hash; size = (Get-Item $dst).Length; sums = "releases/$Version/$platform/SHA256SUMS.txt" }
  licenses = [ordered]@{ nearMount = "releases/$Version/licenses/LICENSE.txt" }
  releaseNotes = "releases/$Version/RELEASE_NOTES.md"
}
$json = $manifest | ConvertTo-Json -Depth 6
foreach ($t in @((Join-Path $releaseDir "manifest.json"), (Join-Path $root "public\manifest.json"), (Join-Path $root "public\latest\manifest.json"))) {
  [System.IO.File]::WriteAllText($t, $json + "`n", $utf8)
}
Write-Host "Public distribution staged at $platDir"

