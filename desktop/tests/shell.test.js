const assert = require('node:assert/strict');
const { after, before, describe, test } = require('node:test');
const { buildUi, hasUiBuild, startDemoServer } = require('../scripts/demo-server');
const { launchShell, poll } = require('./shell-harness');

const BUILD_AND_START_TIMEOUT_MS = 600_000;

let server;
let shell;

describe('electron shell', () => {
  before(
    async () => {
      if (!hasUiBuild()) {
        buildUi();
      }
      server = await startDemoServer();
      shell = await launchShell(server.url);
    },
    { timeout: BUILD_AND_START_TIMEOUT_MS },
  );

  after(async () => {
    await shell?.stop();
    await server?.stop();
  });

  test('shows the day book after demo sign-in', async () => {
    const frontDeskUserId = await poll(
      () =>
        shell.pageValue(`(() => {
          const row = Array.from(document.querySelectorAll('[data-testid="demo-role"]')).find(
            (button) => button.querySelector('.role-name')?.textContent?.trim() === 'Front desk',
          );
          return row?.dataset.userId ?? '';
        })()`),
      (userId) => userId.length > 0,
      'the Front desk role row',
    );
    await shell.browser('click', `[data-testid="demo-role"][data-user-id="${frontDeskUserId}"]`);
    const headers = await poll(
      () => shell.pageValue('document.querySelectorAll("[data-testid=operatory-header]").length'),
      (count) => count === 4,
      'the operatory headers',
    );
    assert.equal(headers, 4);
    assert.equal(await shell.pageValue('location.origin'), server.url);
  });

  test('exposes only an empty frozen adapter to the page', async () => {
    const adapter = await shell.pageValue(
      `JSON.stringify({
        keys: Object.keys(window.prakari),
        frozen: Object.isFrozen(window.prakari),
        node: typeof window.require,
        process: typeof window.process,
      })`,
    );
    assert.deepEqual(JSON.parse(adapter), { keys: [], frozen: true, node: 'undefined', process: 'undefined' });
  });

  test('keeps the web preferences that isolate the page from Node', async () => {
    const preferences = await shell.mainValue(`
      (() => {
        const { BrowserWindow } = process.mainModule.require('electron');
        const { contextIsolation, sandbox, nodeIntegration, webSecurity } =
          BrowserWindow.getAllWindows()[0].webContents.getLastWebPreferences();
        return { contextIsolation, sandbox, nodeIntegration, webSecurity };
      })()
    `);
    assert.deepEqual(preferences, {
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      webSecurity: true,
    });
  });

  test('blocks navigation to another origin and hands http links to the system browser', async () => {
    await shell.pageValue('void (window.location.href = "http://example.invalid/elsewhere")');
    await poll(shell.openedExternally, (opened) => opened.length > 0, 'the external hand-off');
    assert.deepEqual(await shell.openedExternally(), ['http://example.invalid/elsewhere']);
    assert.equal(await shell.pageValue('location.origin'), server.url);
  });

  test('never hands non-http schemes to the system browser', async () => {
    const before = await shell.openedExternally();
    await shell.pageValue(`
      window.open('mailto:x@example.invalid', '_blank');
      void window.open('http://example.invalid/after-mailto', '_blank');
    `);
    const opened = await poll(
      shell.openedExternally,
      (urls) => urls.includes('http://example.invalid/after-mailto'),
      'the hand-off after the non-http link',
    );
    assert.equal(await shell.pageValue('location.origin'), server.url);
    assert.deepEqual(opened, [...before, 'http://example.invalid/after-mailto']);
  });

  test('opens off-origin window.open links in the system browser, not a new window', async () => {
    await shell.pageValue('void window.open("https://example.invalid/popup", "_blank")');
    await poll(
      shell.openedExternally,
      (opened) => opened.includes('https://example.invalid/popup'),
      'the popup hand-off',
    );
    assert.equal((await shell.pageTargets()).length, 1);
  });

  test('denies permission requests', async () => {
    const granted = await shell.pageValue(
      'Notification.requestPermission().then((result) => result, () => "error")',
    );
    assert.notEqual(granted, 'granted');
  });
});
