[CmdletBinding()]
param(
  [string]$Version = '0.1.0',
  [string]$ProgramDataRoot = (Join-Path $env:ProgramData 'Prakari'),
  [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'

if ($Uninstall) {
  foreach ($svc in @('PrakariSupervisor', 'Prakari')) {
    if (Get-Service -Name $svc -ErrorAction SilentlyContinue) {
      Stop-Service -Name $svc -Force -ErrorAction SilentlyContinue
      sc.exe delete $svc | Out-Null
    }
  }
  Write-Output 'Removed PrakariSupervisor and Prakari Windows services.'
  return
}

$releasesDir = Join-Path $ProgramDataRoot 'releases'
$dataDir = Join-Path $ProgramDataRoot 'data'
$shareDir = Join-Path $ProgramDataRoot 'share'
$stagingDir = Join-Path $ProgramDataRoot 'staging'

foreach ($dir in @($ProgramDataRoot, $releasesDir, $dataDir, $shareDir, $stagingDir)) {
  New-Item -ItemType Directory -Path $dir -Force | Out-Null
}

$serverBin = Join-Path $releasesDir "$Version\prakari-server.exe"
$supervisorBin = Join-Path $ProgramDataRoot 'prakari-supervisor.exe'

sc.exe create Prakari binPath= "`"$serverBin`" --db `"$dataDir\office.sqlite`" --share `"$shareDir`"" start= demand obj= "NT SERVICE\Prakari" DisplayName= "Prakari Office Server" | Out-Null
sc.exe sidtype Prakari unrestricted | Out-Null

sc.exe create PrakariSupervisor binPath= "`"$supervisorBin`" --root `"$ProgramDataRoot`"" start= auto obj= "LocalSystem" DisplayName= "Prakari Update Supervisor" | Out-Null

icacls $dataDir /grant "NT SERVICE\Prakari:(OI)(CI)M" /T | Out-Null
icacls $stagingDir /grant "NT SERVICE\Prakari:(OI)(CI)M" /T | Out-Null
icacls $shareDir /grant "NT SERVICE\Prakari:(OI)(CI)M" /T | Out-Null
icacls $releasesDir /grant "NT SERVICE\Prakari:(OI)(CI)RX" /T | Out-Null

Write-Output "Configured two-service SCM layout (PrakariSupervisor + Prakari under $ProgramDataRoot)."
