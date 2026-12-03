$ErrorActionPreference = 'Stop'

$RepoRoot = Split-Path -Parent $PSScriptRoot
$InstallPs1 = Join-Path $RepoRoot 'install\install.ps1'
$TempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("prakari-ps-test-" + [System.Guid]::NewGuid().ToString('N'))

try {
  $feedDir = Join-Path $TempRoot 'feed'
  $relDir = Join-Path $feedDir 'releases\1.4.0'
  $bundleSrc = Join-Path $TempRoot 'bundle-src'
  New-Item -ItemType Directory -Path (Join-Path $bundleSrc 'ui\dist') -Force | Out-Null
  New-Item -ItemType Directory -Path $relDir -Force | Out-Null
  New-Item -ItemType Directory -Path (Join-Path $feedDir 'stable') -Force | Out-Null

  Set-Content -LiteralPath (Join-Path $bundleSrc 'prakari-server.exe') -Value 'MZ-MOCK-SERVER' -Encoding ASCII
  Set-Content -LiteralPath (Join-Path $bundleSrc 'prakari-admin.exe') -Value 'MZ-MOCK-ADMIN' -Encoding ASCII
  Set-Content -LiteralPath (Join-Path $bundleSrc 'ui\dist\index.html') -Value '<!doctype html><title>Prakari</title>' -Encoding UTF8

  $zipPath = Join-Path $relDir 'prakari-server-windows-x86_64.zip'
  Compress-Archive -Path (Join-Path $bundleSrc '*') -DestinationPath $zipPath -Force
  $zipHash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
  $zipSize = (Get-Item -LiteralPath $zipPath).Length

  Set-Content -LiteralPath (Join-Path $feedDir 'delegation.json') -Value '{"format":1,"delegation_seq":1,"keys":[],"revoked_key_ids":[],"expires":"2028-01-01T00:00:00Z"}' -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $feedDir 'delegation.json.sig') -Value '{"signatures":[]}' -Encoding UTF8
  $manifest = @{
    format = 1
    channel = 'stable'
    version = '1.4.0'
    schema_version = 0
    release_seq = 14
    released_at = '2026-12-01T00:00:00Z'
    expires = '2028-01-01T00:00:00Z'
    artifacts = @(
      @{
        target = 'windows-x86_64'
        kind = 'server'
        url = "file://$zipPath"
        size = $zipSize
        hashes = @{ sha256 = $zipHash }
      }
    )
  } | ConvertTo-Json -Depth 6
  Set-Content -LiteralPath (Join-Path $feedDir 'stable\manifest.json') -Value $manifest -Encoding UTF8
  Set-Content -LiteralPath (Join-Path $feedDir 'stable\manifest.json.sig') -Value '{"signatures":[]}' -Encoding UTF8

  $installDir = Join-Path $TempRoot 'installed'
  & $InstallPs1 -BaseUrl "file://$feedDir" -InstallDir $installDir -Version '1.4.0' -NoLaunch
  if (-not (Test-Path (Join-Path $installDir 'releases\1.4.0\prakari-server.exe'))) {
    throw 'Expected prakari-server.exe after install'
  }
  if (-not (Test-Path (Join-Path $installDir 'current.json'))) {
    throw 'Expected current.json after install'
  }

  & $InstallPs1 -InstallDir $installDir -Uninstall
  if (Test-Path $installDir) {
    throw 'Expected clean removal after -Uninstall'
  }

  Add-Content -LiteralPath $zipPath -Value 'TAMPERED'
  $failed = $false
  try {
    & $InstallPs1 -BaseUrl "file://$feedDir" -InstallDir $installDir -NoLaunch
  } catch {
    $failed = $true
  }
  if (-not $failed) {
    throw 'Expected fail-closed rejection on tampered archive'
  }
  if (Test-Path $installDir) {
    throw 'Install directory should not exist after failed verification'
  }

  Write-Output 'PASS: install.Tests.ps1'
} finally {
  if (Test-Path $TempRoot) {
    Remove-Item -LiteralPath $TempRoot -Recurse -Force -ErrorAction SilentlyContinue
  }
}
