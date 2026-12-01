const { execFile, spawn } = require('node:child_process');
const crypto = require('node:crypto');
const path = require('node:path');
const { promisify } = require('node:util');
const { freePort } = require('../scripts/demo-server');

const run = promisify(execFile);

const ELECTRON = path.resolve(__dirname, '..', 'node_modules', '.bin', 'electron');
const MAIN = path.resolve(__dirname, '..', 'src', 'main.js');
const READY_TIMEOUT_MS = 30_000;
const POLL_INTERVAL_MS = 100;
const AGENT_BROWSER_TIMEOUT_MS = 30_000;

function sleep(milliseconds) {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

async function poll(read, accept, description, timeoutMs = 10_000) {
  const deadline = Date.now() + timeoutMs;
  let last;
  while (Date.now() < deadline) {
    try {
      last = await read();
      if (accept(last)) {
        return last;
      }
    } catch (failure) {
      last = failure.message;
    }
    await sleep(POLL_INTERVAL_MS);
  }
  throw new Error(`${description} did not settle within ${timeoutMs} ms, last: ${JSON.stringify(last)}`);
}

async function listTargets(port) {
  const response = await fetch(`http://127.0.0.1:${port}/json/list`);
  return response.json();
}

function inspect(webSocketUrl, expression) {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(webSocketUrl);
    socket.addEventListener('error', () => reject(new Error('inspector connection failed')));
    socket.addEventListener('open', () => {
      socket.send(
        JSON.stringify({
          id: 1,
          method: 'Runtime.evaluate',
          params: { expression, returnByValue: true, awaitPromise: true },
        }),
      );
    });
    socket.addEventListener('message', (event) => {
      const reply = JSON.parse(event.data);
      if (reply.id !== 1) {
        return;
      }
      socket.close();
      if (reply.error || reply.result.exceptionDetails) {
        reject(new Error(JSON.stringify(reply.error ?? reply.result.exceptionDetails)));
        return;
      }
      resolve(reply.result.result.value);
    });
  });
}

function stopGroup(child) {
  if (child.exitCode !== null) {
    return Promise.resolve();
  }
  const exited = new Promise((resolve) => child.once('exit', resolve));
  try {
    process.kill(-child.pid, 'SIGKILL');
  } catch {}
  return exited;
}

const STUB_OPEN_EXTERNAL = `
(() => {
  const { shell } = process.mainModule.require('electron');
  globalThis.openedExternally = [];
  shell.openExternal = async (url) => {
    globalThis.openedExternally.push(url);
  };
})()
`;

const STUB_UNLOAD_DIALOG = `
(() => {
  const { dialog } = process.mainModule.require('electron');
  globalThis.unloadAnswer = 0;
  globalThis.unloadAsked = [];
  dialog.showMessageBoxSync = (_window, options) => {
    globalThis.unloadAsked.push(options);
    return globalThis.unloadAnswer;
  };
})()
`;

async function launchShell(serverUrl, { env } = {}) {
  const rendererPort = await freePort();
  const inspectorPort = await freePort();
  const session = `pk269-${crypto.randomBytes(4).toString('hex')}`;
  const child = spawn(
    ELECTRON,
    [`--remote-debugging-port=${rendererPort}`, `--inspect=${inspectorPort}`, MAIN],
    {
      env: { ...process.env, ...env, PRAKARI_SERVER_URL: serverUrl },
      stdio: 'ignore',
      detached: true,
    },
  );

  async function browser(...args) {
    const { stdout } = await run(
      'agent-browser',
      ['--json', '--session', session, '--cdp', String(rendererPort), ...args],
      { timeout: AGENT_BROWSER_TIMEOUT_MS },
    );
    const envelope = JSON.parse(stdout);
    if (!envelope.success) {
      throw new Error(`agent-browser ${args.join(' ')} failed: ${envelope.error}`);
    }
    return envelope.data;
  }

  async function pageValue(script) {
    const data = await browser('eval', script);
    return data.result;
  }

  async function mainValue(expression) {
    const [target] = await listTargets(inspectorPort);
    return inspect(target.webSocketDebuggerUrl, expression);
  }

  async function pageTargets() {
    const targets = await listTargets(rendererPort);
    return targets.filter((target) => target.type === 'page');
  }

  async function stop() {
    try {
      await run('agent-browser', ['--session', session, 'close'], { timeout: AGENT_BROWSER_TIMEOUT_MS });
    } catch {}
    await stopGroup(child);
  }

  try {
    await poll(pageTargets, (targets) => targets.length === 1, 'the shell window', READY_TIMEOUT_MS);
    await poll(() => mainValue('1'), (value) => value === 1, 'the main process inspector', READY_TIMEOUT_MS);
    await mainValue(STUB_OPEN_EXTERNAL);
    await mainValue(STUB_UNLOAD_DIALOG);
    await poll(
      () => pageValue('document.readyState'),
      (state) => state === 'complete',
      'the page load',
      READY_TIMEOUT_MS,
    );
  } catch (failure) {
    await stop();
    throw failure;
  }

  return {
    browser,
    pageValue,
    mainValue,
    pageTargets,
    stop,
    openedExternally: () => mainValue('globalThis.openedExternally'),
    answerUnloadPrompt: (index) => mainValue(`globalThis.unloadAnswer = ${index}`),
    unloadPrompts: () => mainValue('globalThis.unloadAsked'),
  };
}

module.exports = { launchShell, poll, sleep };
