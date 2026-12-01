const { spawn, spawnSync } = require('node:child_process');
const fs = require('node:fs');
const http = require('node:http');
const net = require('node:net');
const path = require('node:path');

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const UI_DIRECTORY = path.join(REPO_ROOT, 'ui');
const UI_INDEX = path.join(UI_DIRECTORY, 'dist', 'index.html');

function hasUiBuild() {
  return fs.existsSync(UI_INDEX);
}

function buildUi() {
  const result = spawnSync('npm', ['run', 'build'], {
    cwd: UI_DIRECTORY,
    stdio: 'inherit',
    shell: process.platform === 'win32',
  });
  if (result.status !== 0) {
    throw new Error('ui build failed');
  }
}

function freePort() {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.once('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
}

function responds(url) {
  return new Promise((resolve) => {
    const request = http.get(url, (response) => {
      response.resume();
      resolve(response.statusCode === 200);
    });
    request.on('error', () => resolve(false));
    request.setTimeout(1000, () => {
      request.destroy();
      resolve(false);
    });
  });
}

async function waitUntilServing(url, child, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`server exited with code ${child.exitCode}`);
    }
    if (await responds(url)) {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`server did not answer at ${url} within ${timeoutMs} ms`);
}

function stopTree(child) {
  if (child.exitCode !== null) {
    return Promise.resolve();
  }
  const exited = new Promise((resolve) => child.once('exit', resolve));
  if (process.platform === 'win32') {
    spawnSync('taskkill', ['/pid', String(child.pid), '/t', '/f']);
  } else {
    try {
      process.kill(-child.pid, 'SIGTERM');
    } catch {}
  }
  return exited;
}

async function startDemoServer({ port, timeoutMs = 600_000 } = {}) {
  const chosen = port ?? (await freePort());
  const url = `http://127.0.0.1:${chosen}`;
  const child = spawn(
    'cargo',
    ['run', '-p', 'api', '--bin', 'prakari-server', '--', '--demo', '--bind', `127.0.0.1:${chosen}`],
    {
      cwd: REPO_ROOT,
      stdio: ['ignore', 'inherit', 'inherit'],
      detached: process.platform !== 'win32',
    },
  );
  try {
    await waitUntilServing(url, child, timeoutMs);
  } catch (failure) {
    await stopTree(child);
    throw failure;
  }
  return { url, stop: () => stopTree(child) };
}

module.exports = { buildUi, freePort, hasUiBuild, startDemoServer };
