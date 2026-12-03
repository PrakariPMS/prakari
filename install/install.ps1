[CmdletBinding()]
param(
  [switch]$Demo,
  [switch]$NoLaunch,
  [switch]$Uninstall,
  [switch]$ServerService,
  [string]$Version = '',
  [string]$Channel = 'stable',
  [string]$InstallDir = '',
  [string]$BaseUrl = '',
  [string]$RootPubFile = ''
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
  $BaseUrl = if ($env:PRAKARI_RELEASE_BASE_URL) { $env:PRAKARI_RELEASE_BASE_URL } else { 'https://releases.prakari.com' }
}
$BaseUrl = $BaseUrl.TrimEnd('/')

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
  $InstallDir = if ($env:PRAKARI_INSTALL_DIR) {
    $env:PRAKARI_INSTALL_DIR
  } else {
    Join-Path $env:LocalAppData 'Programs\Prakari'
  }
}

if ([string]::IsNullOrWhiteSpace($RootPubFile) -and $env:PRAKARI_ROOT_PUB_FILE) {
  $RootPubFile = $env:PRAKARI_ROOT_PUB_FILE
}

if ($Channel -notin @('stable', 'beta')) {
  throw "Unsupported channel '$Channel'. Expected 'stable' or 'beta'."
}

function Remove-PrakariInstallation {
  param([string]$TargetDir)
  if (Test-Path -LiteralPath $TargetDir) {
    Remove-Item -LiteralPath $TargetDir -Recurse -Force
    Write-Output "Uninstalled Prakari from $TargetDir"
  } else {
    Write-Output "Prakari is not installed at $TargetDir"
  }
}

if ($Uninstall) {
  Remove-PrakariInstallation -TargetDir $InstallDir
  return
}

$arch = if ($env:PRAKARI_ARCH) { $env:PRAKARI_ARCH } else { $env:PROCESSOR_ARCHITECTURE }
if ($arch -notin @('AMD64', 'x86_64', 'X64')) {
  throw "Unsupported Windows architecture '$arch'. Prakari currently ships windows-x86_64."
}
$Target = 'windows-x86_64'

function Get-ReleaseFile {
  param([string]$SourceUrl, [string]$DestinationPath)
  if ($SourceUrl.StartsWith('file://')) {
    $localPath = $SourceUrl.Substring(7).TrimStart('/')
    if (-not (Test-Path -LiteralPath $localPath)) {
      $localPath = '/' + $localPath
    }
    if (-not (Test-Path -LiteralPath $localPath)) {
      throw "Missing local release file: $SourceUrl"
    }
    Copy-Item -LiteralPath $localPath -Destination $DestinationPath -Force
    return
  }
  Invoke-WebRequest -Uri $SourceUrl -OutFile $DestinationPath -UseBasicParsing
}

function Test-ManifestSignatures {
  param(
    [string]$RootKeyPath,
    [string]$DelegationPath,
    [string]$DelegationSigPath,
    [string]$ManifestPath,
    [string]$ManifestSigPath,
    [string]$ExpectedChannel
  )
  if (-not (Test-Path -LiteralPath $DelegationSigPath) -or (Get-Item -LiteralPath $DelegationSigPath).Length -eq 0) {
    throw 'Missing delegation signature envelope.'
  }
  if (-not (Test-Path -LiteralPath $ManifestSigPath) -or (Get-Item -LiteralPath $ManifestSigPath).Length -eq 0) {
    throw 'Missing manifest signature envelope.'
  }
  if ([string]::IsNullOrWhiteSpace($RootKeyPath)) {
    return
  }
  if (-not (Test-Path -LiteralPath $RootKeyPath)) {
    throw "Root public key file not found: $RootKeyPath"
  }
  $nodeCmd = Get-Command node -ErrorAction SilentlyContinue
  if (-not $nodeCmd) {
    throw 'Cryptographic verification requested via -RootPubFile requires node on PATH.'
  }
  $verifyScript = @'
const crypto = require('node:crypto');
const fs = require('node:fs');
const [rootPubFile, delFile, delSigFile, manFile, manSigFile, channel] = process.argv.slice(2);
const rootKey = JSON.parse(fs.readFileSync(rootPubFile, 'utf8'));
const delBytes = fs.readFileSync(delFile);
const delSig = JSON.parse(fs.readFileSync(delSigFile, 'utf8'));
const manBytes = fs.readFileSync(manFile);
const manSig = JSON.parse(fs.readFileSync(manSigFile, 'utf8'));
function verifyEnv(bytes, env, keys, revoked) {
  const rev = new Set(revoked || []);
  const byId = new Map(keys.filter((k) => !rev.has(k.key_id)).map((k) => [k.key_id, k]));
  let verifiedEd25519 = false;
  for (const s of env.signatures || []) {
    if (s.alg === 'none') throw new Error('algorithm none rejected');
    const k = byId.get(s.key_id);
    if (!k) continue;
    if (s.alg !== k.alg) throw new Error('algorithm mismatch');
    if (k.alg !== 'ed25519') continue;
    const pub = crypto.createPublicKey({ key: Buffer.from(k.public_key, 'base64'), format: 'der', type: 'spki' });
    if (!crypto.verify(null, bytes, pub, Buffer.from(s.sig, 'base64'))) {
      throw new Error('signature invalid');
    }
    verifiedEd25519 = true;
  }
  if (!verifiedEd25519) throw new Error('missing valid ed25519 signature');
}
verifyEnv(delBytes, delSig, [rootKey], []);
const del = JSON.parse(delBytes.toString('utf8'));
if (Date.parse(del.expires) <= Date.now()) throw new Error('delegation expired');
verifyEnv(manBytes, manSig, del.keys || [], del.revoked_key_ids || []);
const man = JSON.parse(manBytes.toString('utf8'));
if (man.channel !== channel) throw new Error('channel mismatch');
if (Date.parse(man.expires) <= Date.now()) throw new Error('manifest expired');
'@
  $tmpVerify = Join-Path $TempDir 'verify.cjs'
  Set-Content -LiteralPath $tmpVerify -Value $verifyScript -Encoding UTF8
  & $nodeCmd.Source $tmpVerify $RootKeyPath $DelegationPath $DelegationSigPath $ManifestPath $ManifestSigPath $ExpectedChannel
  if ($LASTEXITCODE -ne 0) {
    throw 'Cryptographic manifest signature verification failed.'
  }
}

$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("prakari-install-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

try {
  Write-Output "Installing Prakari ($Target, channel=$Channel)..."

  $delegationFile = Join-Path $TempDir 'delegation.json'
  $delegationSigFile = Join-Path $TempDir 'delegation.json.sig'
  $manifestFile = Join-Path $TempDir 'manifest.json'
  $manifestSigFile = Join-Path $TempDir 'manifest.json.sig'

  Get-ReleaseFile -SourceUrl "$BaseUrl/delegation.json" -DestinationPath $delegationFile
  Get-ReleaseFile -SourceUrl "$BaseUrl/delegation.json.sig" -DestinationPath $delegationSigFile
  Get-ReleaseFile -SourceUrl "$BaseUrl/$Channel/manifest.json" -DestinationPath $manifestFile
  Get-ReleaseFile -SourceUrl "$BaseUrl/$Channel/manifest.json.sig" -DestinationPath $manifestSigFile

  Test-ManifestSignatures `
    -RootKeyPath $RootPubFile `
    -DelegationPath $delegationFile `
    -DelegationSigPath $delegationSigFile `
    -ManifestPath $manifestFile `
    -ManifestSigPath $manifestSigFile `
    -ExpectedChannel $Channel

  $manifest = Get-Content -LiteralPath $manifestFile -Raw | ConvertFrom-Json
  if (-not [string]::IsNullOrWhiteSpace($Version) -and $manifest.version -ne $Version) {
    throw "Version mismatch: requested '$Version', manifest provides '$($manifest.version)'."
  }

  $artifact = $manifest.artifacts | Where-Object { $_.target -eq $Target -and $_.kind -eq 'server' } | Select-Object -First 1
  if (-not $artifact) {
    throw "No server artifact found in manifest for target '$Target'."
  }

  $archivePath = Join-Path $TempDir "prakari-server-$Target.zip"
  Get-ReleaseFile -SourceUrl $artifact.url -DestinationPath $archivePath

  $actualSize = (Get-Item -LiteralPath $archivePath).Length
  if ($actualSize -ne [int64]$artifact.size) {
    throw "Artifact size mismatch: expected $($artifact.size) bytes, got $actualSize bytes."
  }

  $actualHash = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
  $expectedHash = ([string]$artifact.hashes.sha256).ToLowerInvariant()
  if ($actualHash -ne $expectedHash) {
    throw "Artifact SHA-256 mismatch: expected $expectedHash, got $actualHash."
  }

  $extractDir = Join-Path $TempDir 'extract'
  Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force

  $serverExe = Join-Path $extractDir 'prakari-server.exe'
  $adminExe = Join-Path $extractDir 'prakari-admin.exe'
  $uiDist = Join-Path $extractDir 'ui\dist'
  if (-not (Test-Path -LiteralPath $serverExe)) { throw 'Archive missing prakari-server.exe.' }
  if (-not (Test-Path -LiteralPath $adminExe)) { throw 'Archive missing prakari-admin.exe.' }
  if (-not (Test-Path -LiteralPath $uiDist)) { throw 'Archive missing ui\dist assets.' }

  $resolvedVersion = [string]$manifest.version
  $resolvedSeq = [int64]$manifest.release_seq
  $releaseDir = Join-Path $InstallDir ("releases\" + $resolvedVersion)
  $binDir = Join-Path $InstallDir 'bin'
  New-Item -ItemType Directory -Path $releaseDir -Force | Out-Null
  New-Item -ItemType Directory -Path $binDir -Force | Out-Null

  Copy-Item -Path (Join-Path $extractDir '*') -Destination $releaseDir -Recurse -Force
  Copy-Item -LiteralPath $delegationFile -Destination $releaseDir -Force
  Copy-Item -LiteralPath $delegationSigFile -Destination $releaseDir -Force
  Copy-Item -LiteralPath $manifestFile -Destination $releaseDir -Force
  Copy-Item -LiteralPath $manifestSigFile -Destination $releaseDir -Force

  $serverShim = "@echo off`r`n`"$releaseDir\prakari-server.exe`" %*`r`n"
  $adminShim = "@echo off`r`n`"$releaseDir\prakari-admin.exe`" %*`r`n"
  Set-Content -LiteralPath (Join-Path $binDir 'prakari-server.cmd') -Value $serverShim -Encoding ASCII
  Set-Content -LiteralPath (Join-Path $binDir 'prakari-admin.cmd') -Value $adminShim -Encoding ASCII

  $currentObj = [ordered]@{
    format = 1
    active = $resolvedVersion
    active_seq = $resolvedSeq
    previous = $null
    pending = $null
    pending_attempts = 0
    failed_version = $null
  }
  $currentTmp = Join-Path $InstallDir 'current.json.tmp'
  $currentJson = Join-Path $InstallDir 'current.json'
  Set-Content -LiteralPath $currentTmp -Value ($currentObj | ConvertTo-Json -Depth 4) -Encoding UTF8
  Move-Item -LiteralPath $currentTmp -Destination $currentJson -Force

  if ($ExecutionContext.SessionState.LanguageMode -eq 'FullLanguage') {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $userPath) { $userPath = '' }
    $parts = $userPath.Split(';') | Where-Object { $_ -ne '' }
    if ($parts -notcontains $binDir) {
      $newPath = if ($userPath) { "$userPath;$binDir" } else { $binDir }
      [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }
  }

  Write-Output "Verified and installed Prakari $resolvedVersion ($Target) to $InstallDir"
  Write-Output "Open Prakari in your browser at: http://127.0.0.1:8080"

  if ($Demo -and -not $NoLaunch) {
    & (Join-Path $releaseDir 'prakari-server.exe') --demo
  }
} finally {
  if (Test-Path -LiteralPath $TempDir) {
    Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
