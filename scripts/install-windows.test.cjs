'use strict';

const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const ROOT = path.resolve(__dirname, '..');
const INSTALL_PS1 = path.join(ROOT, 'install', 'install.ps1');
const INSTALL_TESTS_PS1 = path.join(ROOT, 'install', 'install.Tests.ps1');
const NSIS_FILE = path.join(ROOT, 'packaging', 'windows', 'prakari.nsi');
const SCM_SCRIPT = path.join(ROOT, 'packaging', 'windows', 'install-server-services.ps1');
const BUILD_WIN = path.join(ROOT, 'packaging', 'windows', 'build-windows-installer.ps1');

function assertBalancedBraces(filePath) {
  const text = fs.readFileSync(filePath, 'utf8');
  let depth = 0;
  for (const ch of text) {
    if (ch === '{') depth += 1;
    if (ch === '}') depth -= 1;
    assert.ok(depth >= 0, `Unmatched '}' in ${filePath}`);
  }
  assert.equal(depth, 0, `Unclosed '{' in ${filePath}`);
}

test('install.ps1 enforces ADR 0017 Windows install contract, SHA-256 + signature verification, CLM safety, and uninstall', () => {
  const ps1 = fs.readFileSync(INSTALL_PS1, 'utf8');
  assertBalancedBraces(INSTALL_PS1);
  assertBalancedBraces(INSTALL_TESTS_PS1);
  assert.match(ps1, /\[switch\]\$Demo/);
  assert.match(ps1, /\[switch\]\$Uninstall/);
  assert.match(ps1, /\[string\]\$Version/);
  assert.match(ps1, /\[string\]\$InstallDir/);
  assert.match(ps1, /Programs\\Prakari/);
  assert.match(ps1, /Get-FileHash\s+-LiteralPath\s+\$archivePath\s+-Algorithm\s+SHA256/);
  assert.match(ps1, /LanguageMode\s+-eq\s+'FullLanguage'/);
  assert.match(ps1, /http:\/\/127\.0\.0\.1:8080/);
});

test('Windows NSIS installer and two-service SCM scripts match ADR 0017 layout', () => {
  const nsi = fs.readFileSync(NSIS_FILE, 'utf8');
  assert.match(nsi, /RequestExecutionLevel user/);
  assert.match(nsi, /\$LOCALAPPDATA\\Programs\\Prakari/);
  assert.match(nsi, /Prakari-Setup-windows-x86_64\.exe/);
  assert.match(nsi, /WriteUninstaller/);

  const scm = fs.readFileSync(SCM_SCRIPT, 'utf8');
  assertBalancedBraces(SCM_SCRIPT);
  assert.match(scm, /PrakariSupervisor/);
  assert.match(scm, /NT SERVICE\\Prakari/);
  assert.match(scm, /LocalSystem/);
  assert.match(scm, /ProgramData/);

  const buildWin = fs.readFileSync(BUILD_WIN, 'utf8');
  assertBalancedBraces(BUILD_WIN);
  assert.match(buildWin, /signtool/);
  assert.match(buildWin, /makensis/);
});

test('validates install.Tests.ps1 coverage and executes under pwsh when available', () => {
  const psTests = fs.readFileSync(INSTALL_TESTS_PS1, 'utf8');
  assert.match(psTests, /prakari-server-windows-x86_64\.zip/);
  assert.match(psTests, /TAMPERED/);
  assert.match(psTests, /-Uninstall/);
  const probe = spawnSync('pwsh', ['-Version'], { encoding: 'utf8' });
  if (!probe.error && probe.status === 0) {
    const run = spawnSync('pwsh', ['-NoProfile', '-File', INSTALL_TESTS_PS1], { encoding: 'utf8' });
    assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`);
    assert.match(run.stdout, /PASS: install\.Tests\.ps1/);
  }
});
