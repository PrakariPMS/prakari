const assert = require('node:assert/strict');
const { after, afterEach, before, beforeEach, describe, test } = require('node:test');
const { buildUi, hasUiBuild, startDemoServer } = require('../scripts/demo-server');
const { answerCommandPosts, openPerioAsClinician, unsavedText } = require('./perio-held');
const { launchShell, poll } = require('./shell-harness');

const BUILD_AND_START_TIMEOUT_MS = 600_000;
const STAY = 0;
const LEAVE = 1;
const HELD_READING = '1 reading not saved.';
const PROMPT = {
  type: 'warning',
  message: 'Perio readings are not saved, and leaving this page loses them.',
  buttons: ['Stay', 'Leave and lose the readings'],
  defaultId: STAY,
  cancelId: STAY,
  noLink: true,
};

let server;
let shell;

function mainWindow(expression) {
  return shell.mainValue(`(() => {
    const { BrowserWindow } = process.mainModule.require('electron');
    const window = BrowserWindow.getAllWindows()[0];
    return ${expression};
  })()`);
}

function reload() {
  return mainWindow('(window.webContents.reload(), true)');
}

function close() {
  return mainWindow('(window.close(), true)');
}

function quit() {
  return shell.mainValue("(process.mainModule.require('electron').app.quit(), true)");
}

function keepAppRunningWithoutWindows() {
  return shell.mainValue("(process.mainModule.require('electron').app.removeAllListeners('window-all-closed'), true)");
}

function markPage() {
  return shell.pageValue('(window.__shellMarker = true)');
}

function pageMarked() {
  return shell.pageValue('window.__shellMarker === true');
}

function openWindows() {
  return shell.pageTargets().then(
    (targets) => targets.length,
    () => 0,
  );
}

async function holdOneReading() {
  await openPerioAsClinician(shell);
  await answerCommandPosts(shell, 'down');
  await shell.browser('press', '3');
  await poll(() => unsavedText(shell), (text) => text.startsWith(HELD_READING), 'the held reading');
  await markPage();
}

async function asked(count) {
  await poll(() => shell.unloadPrompts(), (prompts) => prompts.length === count, `${count} unload prompts`);
}

describe('electron shell leave prompt with perio readings held', () => {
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

  test('a reload answered Stay keeps the page and the held reading and asks once', async () => {
    await holdOneReading();
    await shell.answerUnloadPrompt(STAY);
    await reload();
    await asked(1);
    assert.deepEqual(await shell.unloadPrompts(), [PROMPT]);
    assert.equal(await shell.pageValue('document.readyState'), 'complete');
    assert.equal(await pageMarked(), true);
    assert.ok((await unsavedText(shell)).startsWith(HELD_READING));
    assert.equal((await shell.unloadPrompts()).length, 1);
  });

  test('a reload answered Leave reloads the page and loses the held reading', async () => {
    await holdOneReading();
    await shell.answerUnloadPrompt(LEAVE);
    await reload();
    await poll(pageMarked, (marked) => marked === false, 'the reloaded page');
    assert.equal((await shell.unloadPrompts()).length, 1);
    assert.equal(await shell.pageValue('document.querySelector("[data-testid=probe-unsaved]") === null'), true);
  });

  test('a window close answered Stay keeps the window and the held reading', async () => {
    await holdOneReading();
    await shell.answerUnloadPrompt(STAY);
    await close();
    await asked(1);
    assert.deepEqual(await shell.unloadPrompts(), [PROMPT]);
    assert.equal(await openWindows(), 1);
    assert.equal(await pageMarked(), true);
    assert.ok((await unsavedText(shell)).startsWith(HELD_READING));
  });

  test('a window close answered Leave closes the window', async () => {
    await holdOneReading();
    await shell.answerUnloadPrompt(LEAVE);
    await keepAppRunningWithoutWindows();
    await close();
    await poll(openWindows, (count) => count === 0, 'the closed window');
    assert.equal((await shell.unloadPrompts()).length, 1);
  });

  test('an app quit answered Stay keeps the app running with the window and the held reading and asks once', async () => {
    await holdOneReading();
    await shell.answerUnloadPrompt(STAY);
    await quit();
    await asked(1);
    assert.deepEqual(await shell.unloadPrompts(), [PROMPT]);
    assert.equal(await shell.mainValue('1'), 1);
    assert.equal(await openWindows(), 1);
    assert.equal(await pageMarked(), true);
    assert.ok((await unsavedText(shell)).startsWith(HELD_READING));
    assert.equal((await shell.unloadPrompts()).length, 1);
  });

  test('a reload with nothing held reloads without asking', async () => {
    await openPerioAsClinician(shell);
    await markPage();
    await reload();
    await poll(pageMarked, (marked) => marked === false, 'the reloaded page');
    assert.deepEqual(await shell.unloadPrompts(), []);
  });

  test('a window close with nothing held closes without asking', async () => {
    await openPerioAsClinician(shell);
    await shell.answerUnloadPrompt(STAY);
    await close();
    await poll(openWindows, (count) => count === 0, 'the closed window');
  });
});
