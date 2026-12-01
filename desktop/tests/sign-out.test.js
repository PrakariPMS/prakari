const assert = require('node:assert/strict');
const { after, afterEach, before, beforeEach, describe, test } = require('node:test');
const { buildUi, hasUiBuild, startDemoServer } = require('../scripts/demo-server');
const { answerCommandPosts, openPerioAsClinician, unsavedText } = require('./perio-held');
const { launchShell, poll } = require('./shell-harness');

const BUILD_AND_START_TIMEOUT_MS = 600_000;
const FRONT_DESK_ROLE = 'Front desk';
const UNLOAD_LOG = '__shellUnloadPrevented';

let server;
let shell;

function showsSignIn() {
  return shell.pageValue(`Array.from(document.querySelectorAll('[data-testid="demo-role"]')).some(
    (button) => button.querySelector('.role-name')?.textContent?.trim() === ${JSON.stringify(FRONT_DESK_ROLE)},
  )`);
}

function unloadPrevented() {
  return shell.pageValue(`(() => {
    const event = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  })()`);
}

async function expireServerSession() {
  const status = await shell.pageValue(
    `window.__realFetch('/api/session', { method: 'DELETE', credentials: 'same-origin' }).then((response) => response.ok)`,
  );
  assert.equal(status, true);
}

async function recordUnloadAnswers() {
  await shell.pageValue(`(() => {
    sessionStorage.removeItem(${JSON.stringify(UNLOAD_LOG)});
    window.addEventListener('beforeunload', (event) => {
      const seen = JSON.parse(sessionStorage.getItem(${JSON.stringify(UNLOAD_LOG)}) || '[]');
      seen.push(event.defaultPrevented);
      sessionStorage.setItem(${JSON.stringify(UNLOAD_LOG)}, JSON.stringify(seen));
    });
    return true;
  })()`);
}

async function unloadAnswers() {
  const raw = await shell.pageValue(`sessionStorage.getItem(${JSON.stringify(UNLOAD_LOG)}) ?? '[]'`);
  return JSON.parse(raw);
}

async function pressKeys(...keys) {
  for (const key of keys) {
    await shell.browser('press', key);
  }
}

describe('electron shell sign-out with perio readings held', () => {
  before(
    async () => {
      if (!hasUiBuild()) {
        buildUi();
      }
      server = await startDemoServer();
    },
    { timeout: BUILD_AND_START_TIMEOUT_MS },
  );

  beforeEach(async () => {
    shell = await launchShell(server.url);
  });

  afterEach(async () => {
    await shell?.stop();
  });

  after(async () => {
    await server?.stop();
  });

  test('Sign in again from the unsaved readings menu reaches the sign-in screen without the leave warning', async () => {
    await openPerioAsClinician(shell);
    await answerCommandPosts(shell, 'unauthenticated');
    await shell.browser('press', '3');
    await poll(() => unsavedText(shell), (text) => text.startsWith('Signed out. 1 reading is not saved'), 'the signed-out sentence');
    assert.equal(await unloadPrevented(), true);
    await pressKeys('Control+Space', 'r', 'u');
    await poll(
      () => shell.pageValue('document.querySelector("[data-testid=menu-title]")?.textContent?.trim() ?? ""'),
      (title) => title === 'Unsaved readings',
      'the unsaved readings menu',
    );
    await expireServerSession();
    await recordUnloadAnswers();
    await shell.browser('press', 'i');
    await poll(showsSignIn, (shown) => shown === true, 'the sign-in screen');
    assert.deepEqual(await unloadAnswers(), [false]);
    assert.deepEqual(await shell.unloadPrompts(), []);
  });

  test('a 401 on a chart read reaches the sign-in screen without the leave warning', async () => {
    await openPerioAsClinician(shell);
    await answerCommandPosts(shell, 'down');
    await shell.browser('press', '3');
    await poll(
      () => unsavedText(shell),
      (text) => text.startsWith('1 reading not saved.'),
      'the held reading',
    );
    assert.equal(await unloadPrevented(), true);
    await expireServerSession();
    await recordUnloadAnswers();
    await pressKeys('Control+Space', 'p', 'c');
    await poll(showsSignIn, (shown) => shown === true, 'the sign-in screen');
    assert.deepEqual(await unloadAnswers(), [false]);
    assert.deepEqual(await shell.unloadPrompts(), []);
  });
});
