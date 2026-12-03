#!/usr/bin/env node
'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const SUPPORTED_TARGETS = [
  'windows-x86_64',
  'macos-aarch64',
  'macos-x86_64',
  'linux-x86_64',
];

const SUPPORTED_CHANNELS = ['stable', 'beta'];
const REQUIRED_ALGORITHMS = ['ed25519'];
const SEMVER_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const DEFAULT_RELEASE_BASE_URL = 'https://releases.prakari.com';

function sha256File(filePath) {
  const bytes = fs.readFileSync(filePath);
  return {
    size: bytes.length,
    sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
  };
}

function generateEd25519Keypair(keyId) {
  if (!keyId || typeof keyId !== 'string') {
    throw new Error('keyId must be a non-empty string');
  }
  const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
  const spkiDer = publicKey.export({ type: 'spki', format: 'der' });
  const pkcs8Pem = privateKey.export({ type: 'pkcs8', format: 'pem' });
  return {
    publicRecord: {
      key_id: keyId,
      alg: 'ed25519',
      public_key: spkiDer.toString('base64'),
    },
    privateKeyPem: pkcs8Pem.toString(),
  };
}

function signBytes(payloadBytes, keyId, privateKeyPem, alg = 'ed25519') {
  if (alg !== 'ed25519') {
    throw new Error(`Unsupported signing algorithm: ${alg}`);
  }
  const key = crypto.createPrivateKey(privateKeyPem);
  const sig = crypto.sign(null, payloadBytes, key);
  return {
    key_id: keyId,
    alg,
    sig: sig.toString('base64'),
  };
}

function createSignatureEnvelope(payloadBytes, signers) {
  return {
    signatures: signers.map((signer) =>
      signBytes(payloadBytes, signer.keyId, signer.privateKeyPem, signer.alg ?? 'ed25519'),
    ),
  };
}

function verifySignatureEnvelope(payloadBytes, envelope, trustedKeys, revokedKeyIds = []) {
  if (!envelope || typeof envelope !== 'object' || !Array.isArray(envelope.signatures)) {
    throw new Error('Invalid signature envelope: missing signatures array');
  }
  const revoked = new Set(revokedKeyIds);
  const keysById = new Map();
  for (const key of trustedKeys) {
    if (!key || typeof key.key_id !== 'string' || typeof key.alg !== 'string' || typeof key.public_key !== 'string') {
      continue;
    }
    if (!revoked.has(key.key_id)) {
      keysById.set(key.key_id, key);
    }
  }

  const verifiedAlgorithms = new Set();
  for (const entry of envelope.signatures) {
    if (!entry || typeof entry.key_id !== 'string' || typeof entry.alg !== 'string' || typeof entry.sig !== 'string') {
      continue;
    }
    if (entry.alg === 'none') {
      throw new Error('Algorithm "none" is forbidden');
    }
    const key = keysById.get(entry.key_id);
    if (!key) continue;
    if (entry.alg !== key.alg) {
      throw new Error(`Algorithm mismatch for key ${entry.key_id}: sig=${entry.alg} key=${key.alg}`);
    }
    if (!REQUIRED_ALGORITHMS.includes(key.alg)) {
      continue;
    }
    const pub = crypto.createPublicKey({
      key: Buffer.from(key.public_key, 'base64'),
      format: 'der',
      type: 'spki',
    });
    const ok = crypto.verify(null, payloadBytes, pub, Buffer.from(entry.sig, 'base64'));
    if (!ok) {
      throw new Error(`Signature verification failed for key ${entry.key_id}`);
    }
    verifiedAlgorithms.add(key.alg);
  }

  for (const required of REQUIRED_ALGORITHMS) {
    if (!verifiedAlgorithms.has(required)) {
      throw new Error(`Missing valid signature for required algorithm: ${required}`);
    }
  }
  return true;
}

function createDelegation({
  delegationSeq,
  keys,
  revokedKeyIds = [],
  expiresAt,
}) {
  if (!Number.isInteger(delegationSeq) || delegationSeq < 1) {
    throw new Error('delegationSeq must be a positive integer');
  }
  if (!Array.isArray(keys) || keys.length === 0) {
    throw new Error('delegation must contain at least one active key');
  }
  if (!expiresAt || Number.isNaN(Date.parse(expiresAt))) {
    throw new Error('expiresAt must be a valid ISO-8601 timestamp');
  }
  return {
    format: 1,
    delegation_seq: delegationSeq,
    keys,
    revoked_key_ids: revokedKeyIds,
    expires: expiresAt,
  };
}

function buildArtifactEntry({ target, kind, filePath, url }) {
  if (!SUPPORTED_TARGETS.includes(target)) {
    throw new Error(`Unsupported target triple: ${target}`);
  }
  const { size, sha256 } = sha256File(filePath);
  return {
    target,
    kind,
    url,
    size,
    hashes: { sha256 },
  };
}

function createManifest({
  channel,
  version,
  schemaVersion,
  releaseSeq,
  releasedAt,
  expiresAt,
  artifacts,
}) {
  if (!SUPPORTED_CHANNELS.includes(channel)) {
    throw new Error(`Unsupported channel: ${channel}`);
  }
  if (typeof version !== 'string' || !SEMVER_RE.test(version)) {
    throw new Error(`Invalid semver version: ${version}`);
  }
  if (!Number.isInteger(schemaVersion) || schemaVersion < 0) {
    throw new Error('schemaVersion must be a non-negative integer');
  }
  if (!Number.isInteger(releaseSeq) || releaseSeq < 1) {
    throw new Error('releaseSeq must be a positive integer');
  }
  if (!releasedAt || Number.isNaN(Date.parse(releasedAt))) {
    throw new Error('releasedAt must be a valid ISO-8601 timestamp');
  }
  if (!expiresAt || Number.isNaN(Date.parse(expiresAt))) {
    throw new Error('expiresAt must be a valid ISO-8601 timestamp');
  }
  if (!Array.isArray(artifacts) || artifacts.length === 0) {
    throw new Error('manifest must include at least one artifact');
  }
  const sortedArtifacts = [...artifacts].sort((a, b) =>
    `${a.target}:${a.kind}`.localeCompare(`${b.target}:${b.kind}`),
  );
  return {
    format: 1,
    channel,
    version,
    schema_version: schemaVersion,
    release_seq: releaseSeq,
    released_at: releasedAt,
    expires: expiresAt,
    artifacts: sortedArtifacts,
  };
}

function verifyReleaseBundle({
  delegationBytes,
  delegationSig,
  manifestBytes,
  manifestSig,
  rootKeys,
  expectedChannel,
  now = new Date(),
  installedSeq = 0,
  installedHashes = null,
  artifactPathsByKey = null,
}) {
  const nowMs = now instanceof Date ? now.getTime() : Date.parse(now);
  verifySignatureEnvelope(delegationBytes, delegationSig, rootKeys, []);
  const delegation = JSON.parse(delegationBytes.toString('utf8'));
  if (delegation.format !== 1) {
    throw new Error(`Unsupported delegation format: ${delegation.format}`);
  }
  const delegationExp = Date.parse(delegation.expires);
  if (Number.isNaN(delegationExp) || delegationExp <= nowMs) {
    throw new Error(`Delegation expired at ${delegation.expires}`);
  }

  verifySignatureEnvelope(
    manifestBytes,
    manifestSig,
    delegation.keys ?? [],
    delegation.revoked_key_ids ?? [],
  );
  const manifest = JSON.parse(manifestBytes.toString('utf8'));
  if (manifest.format !== 1) {
    throw new Error(`Unsupported manifest format: ${manifest.format}`);
  }
  if (expectedChannel && manifest.channel !== expectedChannel) {
    throw new Error(`Channel mismatch: expected ${expectedChannel}, got ${manifest.channel}`);
  }
  if (typeof manifest.version !== 'string' || !SEMVER_RE.test(manifest.version)) {
    throw new Error(`Invalid manifest version: ${manifest.version}`);
  }
  const manifestExp = Date.parse(manifest.expires);
  if (Number.isNaN(manifestExp) || manifestExp <= nowMs) {
    throw new Error(`Manifest expired at ${manifest.expires}`);
  }
  if (!Number.isInteger(manifest.release_seq) || manifest.release_seq < installedSeq) {
    throw new Error(
      `Release sequence downgrade rejected: manifest=${manifest.release_seq} < installed=${installedSeq}`,
    );
  }
  if (manifest.release_seq === installedSeq && installedHashes) {
    for (const artifact of manifest.artifacts) {
      const k = `${artifact.target}:${artifact.kind}`;
      if (installedHashes[k] && installedHashes[k] !== artifact.hashes?.sha256) {
        throw new Error(`Timestamp refresh altered artifact hash for ${k}`);
      }
    }
  }

  if (artifactPathsByKey) {
    for (const artifact of manifest.artifacts) {
      const k = `${artifact.target}:${artifact.kind}`;
      const localPath = artifactPathsByKey[k];
      if (!localPath) continue;
      const actual = sha256File(localPath);
      if (actual.size !== artifact.size) {
        throw new Error(`Artifact size mismatch for ${k}: expected ${artifact.size}, got ${actual.size}`);
      }
      if (actual.sha256 !== artifact.hashes?.sha256) {
        throw new Error(`Artifact SHA-256 mismatch for ${k}: expected ${artifact.hashes?.sha256}, got ${actual.sha256}`);
      }
    }
  }

  return { delegation, manifest };
}

function stableInstallerFilename(target, kind = 'installer') {
  if (kind === 'server') {
    const ext = target === 'windows-x86_64' ? 'zip' : 'tar.gz';
    return `prakari-server-${target}.${ext}`;
  }
  if (target === 'macos-aarch64') return 'Prakari-macos-aarch64.dmg';
  if (target === 'macos-x86_64') return 'Prakari-macos-x86_64.dmg';
  if (target === 'windows-x86_64') return 'Prakari-Setup-windows-x86_64.exe';
  if (target === 'linux-x86_64') return 'prakari-linux-x86_64.tar.gz';
  throw new Error(`Unsupported target: ${target}`);
}

function parseFlags(argv) {
  const flags = {};
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg.startsWith('--')) {
      const key = arg.slice(2);
      const next = argv[i + 1];
      if (next !== undefined && !next.startsWith('--')) {
        flags[key] = next;
        i += 1;
      } else {
        flags[key] = true;
      }
    }
  }
  return flags;
}

function runCli(argv) {
  const [command, ...rest] = argv;
  const flags = parseFlags(rest);

  if (command === 'keygen') {
    const keyId = flags['key-id'] || `prakari-${Date.now()}`;
    const outDir = flags['out-dir'];
    const pair = generateEd25519Keypair(keyId);
    if (outDir) {
      fs.mkdirSync(outDir, { recursive: true });
      fs.writeFileSync(path.join(outDir, `${keyId}.pub.json`), `${JSON.stringify(pair.publicRecord, null, 2)}\n`);
      fs.writeFileSync(path.join(outDir, `${keyId}.key.pem`), pair.privateKeyPem, { mode: 0o600 });
    } else {
      process.stdout.write(`${JSON.stringify(pair.publicRecord, null, 2)}\n`);
    }
    return 0;
  }

  if (command === 'sign-delegation') {
    const seq = Number(flags.seq ?? '1');
    const days = Number(flags['expires-days'] ?? '365');
    const pubFiles = String(flags['ci-pub'] ?? '')
      .split(',')
      .filter(Boolean);
    const keys = pubFiles.map((file) => JSON.parse(fs.readFileSync(file, 'utf8')));
    const revoked = String(flags.revoked ?? '')
      .split(',')
      .filter(Boolean);
    const expiresAt = new Date(Date.now() + days * 86_400_000).toISOString();
    const delegation = createDelegation({ delegationSeq: seq, keys, revokedKeyIds: revoked, expiresAt });
    const bytes = Buffer.from(`${JSON.stringify(delegation, null, 2)}\n`, 'utf8');
    const rootPub = JSON.parse(fs.readFileSync(flags['root-pub'], 'utf8'));
    const rootKeyPem = fs.readFileSync(flags['root-key'], 'utf8');
    const sig = createSignatureEnvelope(bytes, [{ keyId: rootPub.key_id, privateKeyPem: rootKeyPem }]);
    const outDir = flags['out-dir'] || '.';
    fs.mkdirSync(outDir, { recursive: true });
    fs.writeFileSync(path.join(outDir, 'delegation.json'), bytes);
    fs.writeFileSync(path.join(outDir, 'delegation.json.sig'), `${JSON.stringify(sig, null, 2)}\n`);
    return 0;
  }

  if (command === 'build-manifest') {
    const channel = flags.channel || 'stable';
    const version = flags.version;
    const schemaVersion = Number(flags['schema-version'] ?? '0');
    const releaseSeq = Number(flags['release-seq'] ?? '1');
    const expiresDays = Number(flags['expires-days'] ?? '21');
    const baseUrl = String(flags['base-url'] || DEFAULT_RELEASE_BASE_URL).replace(/\/+$/, '');
    const artifactsDir = flags['artifacts-dir'];
    const outDir = flags['out-dir'] || '.';
    const ciPub = JSON.parse(fs.readFileSync(flags['ci-pub'], 'utf8'));
    const ciKeyPem = fs.readFileSync(flags['ci-key'], 'utf8');

    const artifacts = [];
    for (const target of SUPPORTED_TARGETS) {
      for (const kind of ['server', 'installer']) {
        const filename = stableInstallerFilename(target, kind);
        const full = path.join(artifactsDir, filename);
        if (!fs.existsSync(full)) continue;
        const url =
          kind === 'server'
            ? `${baseUrl}/releases/${version}/${filename}`
            : `${baseUrl}/${channel}/latest/${filename}`;
        artifacts.push(buildArtifactEntry({ target, kind, filePath: full, url }));
      }
      if (target === 'linux-x86_64') {
        const debFile = path.join(artifactsDir, 'prakari-linux-x86_64.deb');
        if (fs.existsSync(debFile)) {
          artifacts.push(
            buildArtifactEntry({
              target,
              kind: 'deb',
              filePath: debFile,
              url: `${baseUrl}/${channel}/latest/prakari-linux-x86_64.deb`,
            }),
          );
        }
      }
    }

    const now = new Date();
    const manifest = createManifest({
      channel,
      version,
      schemaVersion,
      releaseSeq,
      releasedAt: now.toISOString(),
      expiresAt: new Date(now.getTime() + expiresDays * 86_400_000).toISOString(),
      artifacts,
    });
    const bytes = Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`, 'utf8');
    const sig = createSignatureEnvelope(bytes, [{ keyId: ciPub.key_id, privateKeyPem: ciKeyPem }]);
    const channelDir = path.join(outDir, channel);
    fs.mkdirSync(channelDir, { recursive: true });
    fs.writeFileSync(path.join(channelDir, 'manifest.json'), bytes);
    fs.writeFileSync(path.join(channelDir, 'manifest.json.sig'), `${JSON.stringify(sig, null, 2)}\n`);
    return 0;
  }

  if (command === 'verify') {
    const rootKeys = [JSON.parse(fs.readFileSync(flags['root-pub'], 'utf8'))];
    const delegationBytes = fs.readFileSync(flags.delegation);
    const delegationSig = JSON.parse(fs.readFileSync(flags['delegation-sig'], 'utf8'));
    const manifestBytes = fs.readFileSync(flags.manifest);
    const manifestSig = JSON.parse(fs.readFileSync(flags['manifest-sig'], 'utf8'));
    const expectedChannel = flags.channel || undefined;
    const artifactPathsByKey = {};
    if (flags['artifacts-dir']) {
      for (const target of SUPPORTED_TARGETS) {
        for (const kind of ['server', 'installer']) {
          const full = path.join(flags['artifacts-dir'], stableInstallerFilename(target, kind));
          if (fs.existsSync(full)) artifactPathsByKey[`${target}:${kind}`] = full;
        }
      }
    }
    const { manifest } = verifyReleaseBundle({
      delegationBytes,
      delegationSig,
      manifestBytes,
      manifestSig,
      rootKeys,
      expectedChannel,
      artifactPathsByKey: Object.keys(artifactPathsByKey).length > 0 ? artifactPathsByKey : null,
    });
    process.stdout.write(`VERIFIED channel=${manifest.channel} version=${manifest.version} seq=${manifest.release_seq} artifacts=${manifest.artifacts.length}\n`);
    return 0;
  }

  process.stderr.write(
    'Usage: node scripts/release.cjs <keygen|sign-delegation|build-manifest|verify> [flags]\n',
  );
  return 1;
}

if (require.main === module) {
  try {
    process.exitCode = runCli(process.argv.slice(2));
  } catch (err) {
    process.stderr.write(`release error: ${err.message}\n`);
    process.exitCode = 1;
  }
}

module.exports = {
  SUPPORTED_TARGETS,
  SUPPORTED_CHANNELS,
  REQUIRED_ALGORITHMS,
  DEFAULT_RELEASE_BASE_URL,
  sha256File,
  generateEd25519Keypair,
  signBytes,
  createSignatureEnvelope,
  verifySignatureEnvelope,
  createDelegation,
  buildArtifactEntry,
  createManifest,
  verifyReleaseBundle,
  stableInstallerFilename,
  runCli,
};
