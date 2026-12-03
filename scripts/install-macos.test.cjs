'use strict';

const assert = require('node:assert/strict');
const { execFileSync, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

const release = require('./release.cjs');

const ROOT = path.resolve(__dirname, '..');
const INSTALL_SH = path.join(ROOT, 'install', 'install.sh');
const MACOS_PKG_SCRIPT = path.join(ROOT, 'packaging', 'macos', 'build-macos-installer.sh');
const MACOS_PLIST = path.join(ROOT, 'packaging', 'macos', 'com.prakari.server.plist');

function makeTempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'prakari-install-macos-'));
}

function buildMockFeed(dir, targets = ['macos-aarch64', 'macos-x86_64']) {
  const keysDir = path.join(dir, 'keys');
  const feedDir = path.join(dir, 'feed');
  const relDir = path.join(feedDir, 'releases', '1.2.0');
  const stageDir = path.join(dir, 'bundle-src');
  fs.mkdirSync(keysDir, { recursive: true });
  fs.mkdirSync(relDir, { recursive: true });
  fs.mkdirSync(path.join(stageDir, 'ui', 'dist'), { recursive: true });

  fs.writeFileSync(path.join(stageDir, 'prakari-server'), '#!/bin/sh\necho "prakari-server-1.2.0"\n', { mode: 0o755 });
  fs.writeFileSync(path.join(stageDir, 'prakari-admin'), '#!/bin/sh\necho "prakari-admin-1.2.0"\n', { mode: 0o755 });
  fs.writeFileSync(path.join(stageDir, 'ui', 'dist', 'index.html'), '<!doctype html><title>Prakari</title>\n');

  const root = release.generateEd25519Keypair('root-2026');
  const ci = release.generateEd25519Keypair('ci-2026');
  const rootPubFile = path.join(keysDir, 'root.pub.json');
  fs.writeFileSync(rootPubFile, `${JSON.stringify(root.publicRecord, null, 2)}\n`);

  const artifacts = [];
  for (const target of targets) {
    const archivePath = path.join(relDir, `prakari-server-${target}.tar.gz`);
    execFileSync('tar', ['-czf', archivePath, '-C', stageDir, '.']);
    artifacts.push(
      release.buildArtifactEntry({
        target,
        kind: 'server',
        filePath: archivePath,
        url: `file://${archivePath}`,
      }),
    );
  }

  const delegation = release.createDelegation({
    delegationSeq: 1,
    keys: [ci.publicRecord],
    expiresAt: '2028-01-01T00:00:00Z',
  });
  const delegationBytes = Buffer.from(`${JSON.stringify(delegation, null, 2)}\n`);
  const delegationSig = release.createSignatureEnvelope(delegationBytes, [
    { keyId: root.publicRecord.key_id, privateKeyPem: root.privateKeyPem },
  ]);
  fs.writeFileSync(path.join(feedDir, 'delegation.json'), delegationBytes);
  fs.writeFileSync(path.join(feedDir, 'delegation.json.sig'), `${JSON.stringify(delegationSig, null, 2)}\n`);

  const manifest = release.createManifest({
    channel: 'stable',
    version: '1.2.0',
    schemaVersion: 0,
    releaseSeq: 12,
    releasedAt: '2026-12-01T00:00:00Z',
    expiresAt: '2028-01-01T00:00:00Z',
    artifacts,
  });
  const manifestBytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`);
  const manifestSig = release.createSignatureEnvelope(manifestBytes, [
    { keyId: ci.publicRecord.key_id, privateKeyPem: ci.privateKeyPem },
  ]);
  fs.mkdirSync(path.join(feedDir, 'stable'), { recursive: true });
  fs.writeFileSync(path.join(feedDir, 'stable', 'manifest.json'), manifestBytes);
  fs.writeFileSync(path.join(feedDir, 'stable', 'manifest.json.sig'), `${JSON.stringify(manifestSig, null, 2)}\n`);

  return { feedDir, relDir, rootPubFile };
}

test('install.sh macOS path verifies signature + SHA-256, installs cleanly for arm64 and x86_64, and uninstalls cleanly', () => {
  const dir = makeTempDir();
  try {
    const { feedDir, rootPubFile } = buildMockFeed(dir);

    for (const [unameM, expectedTarget] of [
      ['arm64', 'macos-aarch64'],
      ['x86_64', 'macos-x86_64'],
    ]) {
      const prefix = path.join(dir, `install-${unameM}`);
      const res = spawnSync(
        'sh',
        [
          INSTALL_SH,
          '--base-url', `file://${feedDir}`,
          '--root-pub', rootPubFile,
          '--prefix', prefix,
          '--version', '1.2.0',
          '--service',
          '--no-launch',
        ],
        {
          encoding: 'utf8',
          env: { ...process.env, PRAKARI_UNAME_S: 'Darwin', PRAKARI_UNAME_M: unameM },
        },
      );
      assert.equal(res.status, 0, res.stderr);
      assert.match(res.stdout, new RegExp(`Verified and installed Prakari 1\\.2\\.0 \\(${expectedTarget}\\)`));
      assert.match(res.stdout, /http:\/\/127\.0\.0\.1:8080/);
      assert.equal(fs.existsSync(path.join(prefix, 'bin', 'prakari-server')), true);
      assert.equal(fs.existsSync(path.join(prefix, 'bin', 'prakari-admin')), true);
      assert.equal(fs.existsSync(path.join(prefix, 'releases', '1.2.0', 'ui', 'dist', 'index.html')), true);
      assert.equal(fs.existsSync(path.join(prefix, 'service', 'com.prakari.server.plist')), true);
      const current = JSON.parse(fs.readFileSync(path.join(prefix, 'current.json'), 'utf8'));
      assert.equal(current.active, '1.2.0');
      assert.equal(current.active_seq, 12);

      const un = spawnSync('sh', [INSTALL_SH, '--prefix', prefix, '--uninstall'], { encoding: 'utf8' });
      assert.equal(un.status, 0, un.stderr);
      assert.equal(fs.existsSync(prefix), false);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('install.sh macOS path fails closed on tampered manifest signature or corrupted artifact checksum', () => {
  const dir = makeTempDir();
  try {
    const { feedDir, relDir, rootPubFile } = buildMockFeed(dir, ['macos-aarch64']);
    const prefix = path.join(dir, 'tampered-prefix');

    const archive = path.join(relDir, 'prakari-server-macos-aarch64.tar.gz');
    const origArchive = fs.readFileSync(archive);
    fs.writeFileSync(archive, Buffer.concat([origArchive, Buffer.from('CORRUPT')]));
    const badHash = spawnSync(
      'sh',
      [INSTALL_SH, '--base-url', `file://${feedDir}`, '--root-pub', rootPubFile, '--prefix', prefix],
      { encoding: 'utf8', env: { ...process.env, PRAKARI_UNAME_S: 'Darwin', PRAKARI_UNAME_M: 'arm64' } },
    );
    assert.notEqual(badHash.status, 0);
    assert.match(badHash.stderr, /size mismatch|SHA-256 mismatch/);
    assert.equal(fs.existsSync(prefix), false);

    fs.writeFileSync(archive, origArchive);
    const manPath = path.join(feedDir, 'stable', 'manifest.json');
    fs.writeFileSync(manPath, fs.readFileSync(manPath, 'utf8').replace('1.2.0', '9.9.9'));
    const badSig = spawnSync(
      'sh',
      [INSTALL_SH, '--base-url', `file://${feedDir}`, '--root-pub', rootPubFile, '--prefix', prefix],
      { encoding: 'utf8', env: { ...process.env, PRAKARI_UNAME_S: 'Darwin', PRAKARI_UNAME_M: 'arm64' } },
    );
    assert.notEqual(badSig.status, 0);
    assert.match(badSig.stderr, /signature verification failed/);
    assert.equal(fs.existsSync(prefix), false);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('macOS packaging scripts and launchd plist pass POSIX syntax and ADR 0017 layout checks', () => {
  const shCheck = spawnSync('sh', ['-n', INSTALL_SH], { encoding: 'utf8' });
  assert.equal(shCheck.status, 0, shCheck.stderr);
  const pkgCheck = spawnSync('sh', ['-n', MACOS_PKG_SCRIPT], { encoding: 'utf8' });
  assert.equal(pkgCheck.status, 0, pkgCheck.stderr);
  const plist = fs.readFileSync(MACOS_PLIST, 'utf8');
  assert.match(plist, /<string>_prakari<\/string>/);
  assert.match(plist, /\/Library\/Application Support\/Prakari/);
  const pkgScript = fs.readFileSync(MACOS_PKG_SCRIPT, 'utf8');
  assert.match(pkgScript, /AppTranslocation/);
  assert.match(pkgScript, /NSLocalNetworkUsageDescription/);
  assert.match(pkgScript, /_prakari\._tcp/);
});
