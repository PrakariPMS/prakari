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
const LINUX_BUILD = path.join(ROOT, 'packaging', 'linux', 'build-linux-installer.sh');
const LINUX_DESKTOP_INSTALL = path.join(ROOT, 'packaging', 'linux', 'install-desktop.sh');
const LINUX_SERVICE = path.join(ROOT, 'packaging', 'linux', 'prakari.service');
const LINUX_APPARMOR = path.join(ROOT, 'packaging', 'linux', 'apparmor-prakari');
const LINUX_DESKTOP = path.join(ROOT, 'packaging', 'linux', 'prakari.desktop');

function makeTempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'prakari-install-linux-'));
}

function buildLinuxFeed(dir) {
  const keysDir = path.join(dir, 'keys');
  const feedDir = path.join(dir, 'feed');
  const relDir = path.join(feedDir, 'releases', '1.3.0');
  const stageDir = path.join(dir, 'bundle-src');
  fs.mkdirSync(keysDir, { recursive: true });
  fs.mkdirSync(relDir, { recursive: true });
  fs.mkdirSync(path.join(stageDir, 'ui', 'dist'), { recursive: true });

  fs.writeFileSync(path.join(stageDir, 'prakari-server'), '#!/bin/sh\necho "prakari-linux"\n', { mode: 0o755 });
  fs.writeFileSync(path.join(stageDir, 'prakari-admin'), '#!/bin/sh\necho "prakari-admin-linux"\n', { mode: 0o755 });
  fs.writeFileSync(path.join(stageDir, 'ui', 'dist', 'index.html'), '<!doctype html><title>Prakari</title>\n');

  const root = release.generateEd25519Keypair('root-2026');
  const ci = release.generateEd25519Keypair('ci-2026');
  const rootPubFile = path.join(keysDir, 'root.pub.json');
  fs.writeFileSync(rootPubFile, `${JSON.stringify(root.publicRecord, null, 2)}\n`);

  const archivePath = path.join(relDir, 'prakari-server-linux-x86_64.tar.gz');
  execFileSync('tar', ['-czf', archivePath, '-C', stageDir, '.']);
  const artifact = release.buildArtifactEntry({
    target: 'linux-x86_64',
    kind: 'server',
    filePath: archivePath,
    url: `file://${archivePath}`,
  });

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
    version: '1.3.0',
    schemaVersion: 0,
    releaseSeq: 13,
    releasedAt: '2026-12-01T00:00:00Z',
    expiresAt: '2028-01-01T00:00:00Z',
    artifacts: [artifact],
  });
  const manifestBytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`);
  const manifestSig = release.createSignatureEnvelope(manifestBytes, [
    { keyId: ci.publicRecord.key_id, privateKeyPem: ci.privateKeyPem },
  ]);
  fs.mkdirSync(path.join(feedDir, 'stable'), { recursive: true });
  fs.writeFileSync(path.join(feedDir, 'stable', 'manifest.json'), manifestBytes);
  fs.writeFileSync(path.join(feedDir, 'stable', 'manifest.json.sig'), `${JSON.stringify(manifestSig, null, 2)}\n`);

  return { feedDir, archivePath, rootPubFile };
}

test('install.sh Linux x86_64 verifies signatures + SHA-256, writes systemd unit, and uninstalls cleanly', () => {
  const dir = makeTempDir();
  try {
    const { feedDir, rootPubFile } = buildLinuxFeed(dir);
    const prefix = path.join(dir, 'linux-prefix');

    const res = spawnSync(
      'sh',
      [
        INSTALL_SH,
        '--base-url', `file://${feedDir}`,
        '--root-pub', rootPubFile,
        '--prefix', prefix,
        '--service',
        '--no-launch',
      ],
      { encoding: 'utf8', env: { ...process.env, PRAKARI_UNAME_S: 'Linux', PRAKARI_UNAME_M: 'x86_64' } },
    );
    assert.equal(res.status, 0, res.stderr);
    assert.match(res.stdout, /Verified and installed Prakari 1\.3\.0 \(linux-x86_64\)/);
    assert.equal(fs.existsSync(path.join(prefix, 'bin', 'prakari-server')), true);
    assert.equal(fs.existsSync(path.join(prefix, 'service', 'prakari.service')), true);

    const unit = fs.readFileSync(path.join(prefix, 'service', 'prakari.service'), 'utf8');
    assert.match(unit, /\[Unit\]/);
    assert.match(unit, /\[Service\]/);
    assert.match(unit, /ExecStart=/);

    const un = spawnSync('sh', [INSTALL_SH, '--prefix', prefix, '--uninstall'], { encoding: 'utf8' });
    assert.equal(un.status, 0, un.stderr);
    assert.equal(fs.existsSync(prefix), false);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('install.sh Linux path rejects tampered artifact and unsupported architecture', () => {
  const dir = makeTempDir();
  try {
    const { feedDir, archivePath, rootPubFile } = buildLinuxFeed(dir);
    const prefix = path.join(dir, 'bad-linux');

    const badArch = spawnSync(
      'sh',
      [INSTALL_SH, '--base-url', `file://${feedDir}`, '--root-pub', rootPubFile, '--prefix', prefix],
      { encoding: 'utf8', env: { ...process.env, PRAKARI_UNAME_S: 'Linux', PRAKARI_UNAME_M: 'riscv64' } },
    );
    assert.notEqual(badArch.status, 0);
    assert.match(badArch.stderr, /unsupported Linux architecture/);

    fs.appendFileSync(archivePath, 'TAMPER');
    const badHash = spawnSync(
      'sh',
      [INSTALL_SH, '--base-url', `file://${feedDir}`, '--root-pub', rootPubFile, '--prefix', prefix],
      { encoding: 'utf8', env: { ...process.env, PRAKARI_UNAME_S: 'Linux', PRAKARI_UNAME_M: 'x86_64' } },
    );
    assert.notEqual(badHash.status, 0);
    assert.match(badHash.stderr, /size mismatch|SHA-256 mismatch/);
    assert.equal(fs.existsSync(prefix), false);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('Linux packaging scripts, systemd unit, AppArmor profile, and tarball build pass ADR 0017 checks', () => {
  const dir = makeTempDir();
  try {
    assert.equal(spawnSync('sh', ['-n', LINUX_BUILD], { encoding: 'utf8' }).status, 0);
    assert.equal(spawnSync('sh', ['-n', LINUX_DESKTOP_INSTALL], { encoding: 'utf8' }).status, 0);

    const desktopInstall = fs.readFileSync(LINUX_DESKTOP_INSTALL, 'utf8');
    assert.equal(desktopInstall.includes('--no-sandbox'), false);
    assert.match(desktopInstall, /apparmor_restrict_unprivileged_userns/);

    const service = fs.readFileSync(LINUX_SERVICE, 'utf8');
    assert.match(service, /User=prakari/);
    assert.match(service, /\/var\/lib\/prakari/);

    const apparmor = fs.readFileSync(LINUX_APPARMOR, 'utf8');
    assert.match(apparmor, /profile prakari @\{HOME\}\/\.local\/share\/prakari\/\*\/prakari flags=\(unconfined\)/);
    assert.match(apparmor, /userns,/);

    const desktop = fs.readFileSync(LINUX_DESKTOP, 'utf8');
    assert.match(desktop, /\[Desktop Entry\]/);

    const fakeServer = path.join(dir, 'prakari-server');
    const fakeAdmin = path.join(dir, 'prakari-admin');
    fs.writeFileSync(fakeServer, '#!/bin/sh\necho ok\n', { mode: 0o755 });
    fs.writeFileSync(fakeAdmin, '#!/bin/sh\necho ok\n', { mode: 0o755 });
    const outDir = path.join(dir, 'out');
    const build = spawnSync('sh', [LINUX_BUILD, '1.3.0', outDir], {
      cwd: ROOT,
      encoding: 'utf8',
      env: { ...process.env, PRAKARI_SERVER_BIN: fakeServer, PRAKARI_ADMIN_BIN: fakeAdmin },
    });
    assert.equal(build.status, 0, build.stderr);
    const tarFile = path.join(outDir, 'prakari-linux-x86_64.tar.gz');
    assert.equal(fs.existsSync(tarFile), true);
    const listing = execFileSync('tar', ['-tzf', tarFile], { encoding: 'utf8' });
    assert.match(listing, /install-desktop\.sh/);
    assert.match(listing, /prakari\.service/);
    assert.match(listing, /apparmor-prakari/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
