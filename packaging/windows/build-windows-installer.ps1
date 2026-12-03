[CmdletBinding()]
param(
  [string]$Version = '0.1.0',
  [string]$OutDir = 'dist\windows'
)

$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$stageDir = Join-Path (Join-Path $OutDir 'stage') ''
New-Item -ItemType Directory -Path (Join-Path $stageDir 'ui') -Force | Out-Null

if ($env:PRAKARI_SERVER_BIN -and (Test-Path -LiteralPath $env:PRAKARI_SERVER_BIN)) {
  Copy-Item -LiteralPath $env:PRAKARI_SERVER_BIN -Destination (Join-Path $stageDir 'prakari-server.exe') -Force
}
if ($env:PRAKARI_ADMIN_BIN -and (Test-Path -LiteralPath $env:PRAKARI_ADMIN_BIN)) {
  Copy-Item -LiteralPath $env:PRAKARI_ADMIN_BIN -Destination (Join-Path $stageDir 'prakari-admin.exe') -Force
}
if (Test-Path -LiteralPath 'ui\dist') {
  Copy-Item -Path 'ui\dist' -Destination (Join-Path $stageDir 'ui\dist') -Recurse -Force
}
Copy-Item -LiteralPath 'packaging\windows\install-server-services.ps1' -Destination $stageDir -Force

Copy-Item -LiteralPath 'packaging\windows\prakari.nsi' -Destination $OutDir -Force

$makensis = Get-Command makensis -ErrorAction SilentlyContinue
if ($makensis) {
  Push-Location $OutDir
  try {
    & $makensis.Source "/DVERSION=$Version" 'prakari.nsi'
    if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
  } finally {
    Pop-Location
  }
  $setupExe = Join-Path $OutDir 'Prakari-Setup-windows-x86_64.exe'
  if ($env:WINDOWS_SIGN_PFX -and $env:WINDOWS_SIGN_PASSWORD -and (Get-Command signtool -ErrorAction SilentlyContinue)) {
    & signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /f $env:WINDOWS_SIGN_PFX /p $env:WINDOWS_SIGN_PASSWORD $setupExe
    if ($LASTEXITCODE -ne 0) { throw 'Authenticode signing failed' }
  }
}

Write-Output "Packaged Windows installer artifacts in $OutDir"
