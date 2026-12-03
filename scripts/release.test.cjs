'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

const release = require('./release.cjs');

function makeTempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'prakari-release-test-'));
}

function buildSignedFixture(dir, overrides = {}) {
  const root = release.generateEd25519Keypair('root-2026');
  const ci = release.generateEd25519Keypair('ci-2026-h2');

  const artifactsDir = path.join(dir, 'artifacts');
  fs.mkdirSync(artifactsDir, { recursive: true });
  const artifacts = [];
  const artifactPathsByKey = {};

  for (const target of release.SUPPORTED_TARGETS) {
    for (const kind of ['server', 'installer']) {
      const file = path.join(artifactsDir, release.stableInstallerFilename(target, kind));
      fs.writeFileSync(file, `prakari-${target}-${kind}-1.0.0`);
      const entry = release.buildArtifactEntry({
        target,
        kind,
        filePath: file,
        url: `https://releases.prakari.com/releases/1.0.0/${path.basename(file)}`,
      });
      artifacts.push(entry);
      artifactPathsByKey[`${target}:${kind}`] = file;
    }
  }

  const now = new Date('2026-12-01T12:00:00Z');
  const delegation = release.createDelegation({
    delegationSeq: 1,
    keys: [ci.publicRecord],
    revokedKeyIds: overrides.revokedKeyIds ?? [],
    expiresAt: overrides.delegationExpires ?? '2027-12-01T12:00:00Z',
  });
  const delegationBytes = Buffer.from(`${JSON.stringify(delegation, null, 2)}\n`);
  const delegationSig = release.createSignatureEnvelope(delegationBytes, [
    { keyId: root.publicRecord.key_id, privateKeyPem: root.privateKeyPem },
  ]);

  const manifest = release.createManifest({
    channel: overrides.channel ?? 'stable',
    version: overrides.version ?? '1.0.0',
    schemaVersion: 0,
    releaseSeq: overrides.releaseSeq ?? 10,
    releasedAt: now.toISOString(),
    expiresAt: overrides.manifestExpires ?? '2026-12-22T12:00:00Z',
    artifacts,
  });
  const manifestBytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`);
  const manifestSig = release.createSignatureEnvelope(manifestBytes, [
    { keyId: ci.publicRecord.key_id, privateKeyPem: ci.privateKeyPem },
  ]);

  return {
    root,
    ci,
    now,
    delegationBytes,
    delegationSig,
    manifestBytes,
    manifestSig,
    artifactPathsByKey,
  };
}

test('builds and verifies ADR 0017 signed delegation and 4-target manifest bundle', () => {
  const dir = makeTempDir();
  try {
    const fx = buildSignedFixture(dir);
    const result = release.verifyReleaseBundle({
      delegationBytes: fx.delegationBytes,
      delegationSig: fx.delegationSig,
      manifestBytes: fx.manifestBytes,
      manifestSig: fx.manifestSig,
      rootKeys: [fx.root.publicRecord],
      expectedChannel: 'stable',
      now: fx.now,
      artifactPathsByKey: fx.artifactPathsByKey,
    });
    assert.equal(result.manifest.version, '1.0.0');
    assert.equal(result.manifest.artifacts.length, 8);
    assert.deepEqual(
      [...new Set(result.manifest.artifacts.map((a) => a.target))].sort(),
      [...release.SUPPORTED_TARGETS].sort(),
    );
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('rejects tampered artifact bytes, tampered manifest bytes, and revoked CI signing keys', () => {
  const dir = makeTempDir();
  try {
    const fx = buildSignedFixture(dir);

    const macFile = fx.artifactPathsByKey['macos-aarch64:server'];
    fs.appendFileSync(macFile, 'TAMPERED');
    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: fx.delegationSig,
          manifestBytes: fx.manifestBytes,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'stable',
          now: fx.now,
          artifactPathsByKey: fx.artifactPathsByKey,
        }),
      /size mismatch|SHA-256 mismatch/,
    );

    const tamperedManifest = Buffer.from(fx.manifestBytes.toString('utf8').replace('1.0.0', '1.0.1'));
    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: fx.delegationSig,
          manifestBytes: tamperedManifest,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'stable',
          now: fx.now,
        }),
      /Signature verification failed/,
    );

    const revokedFx = buildSignedFixture(dir, { revokedKeyIds: ['ci-2026-h2'] });
    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: revokedFx.delegationBytes,
          delegationSig: revokedFx.delegationSig,
          manifestBytes: revokedFx.manifestBytes,
          manifestSig: revokedFx.manifestSig,
          rootKeys: [revokedFx.root.publicRecord],
          expectedChannel: 'stable',
          now: revokedFx.now,
        }),
      /Missing valid signature/,
    );
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('rejects algorithm downgrade, cross-channel substitution, sequence downgrade, and expired manifests', () => {
  const dir = makeTempDir();
  try {
    const fx = buildSignedFixture(dir);

    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: { signatures: [{ key_id: 'root-2026', alg: 'none', sig: '' }] },
          manifestBytes: fx.manifestBytes,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'stable',
          now: fx.now,
        }),
      /Algorithm "none" is forbidden/,
    );

    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: fx.delegationSig,
          manifestBytes: fx.manifestBytes,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'beta',
          now: fx.now,
        }),
      /Channel mismatch/,
    );

    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: fx.delegationSig,
          manifestBytes: fx.manifestBytes,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'stable',
          now: fx.now,
          installedSeq: 11,
        }),
      /Release sequence downgrade rejected/,
    );

    assert.throws(
      () =>
        release.verifyReleaseBundle({
          delegationBytes: fx.delegationBytes,
          delegationSig: fx.delegationSig,
          manifestBytes: fx.manifestBytes,
          manifestSig: fx.manifestSig,
          rootKeys: [fx.root.publicRecord],
          expectedChannel: 'stable',
          now: new Date('2027-01-15T00:00:00Z'),
        }),
      /Manifest expired/,
    );
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
