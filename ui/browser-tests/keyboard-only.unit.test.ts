import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { it } from 'node:test';
import { fileURLToPath } from 'node:url';
import { createContext, runInContext } from 'node:vm';

import { Browser } from './browser.ts';
import { runKeyboardTest } from './keyboard.ts';
import { parsePointerEvents, pointerHelperMessage, pointerReport } from './keyboard-only.ts';

const OBSERVER = readFileSync(fileURLToPath(new URL('./observe-fetch.js', import.meta.url)), 'utf8');

type Listener = (event: unknown) => void;
type Sandbox = Record<string, unknown>;

function storage() {
  const map = new Map<string, string>();
  return {
    getItem: (key: string) => map.get(key) ?? null,
    setItem: (key: string, value: string) => map.set(key, value),
    removeItem: (key: string) => map.delete(key),
  };
}

function load(sessionStorage: ReturnType<typeof storage>) {
  const listeners: Array<{ type: string; listener: Listener; capture: boolean }> = [];
  const sandbox: Sandbox = {
    sessionStorage,
    URL,
    Request: class {},
    Response,
    fetch: async () => new Response('{}'),
  };
  sandbox.window = sandbox;
  sandbox.addEventListener = (type: string, listener: Listener, capture: boolean) => {
    listeners.push({ type, listener, capture });
  };
  createContext(sandbox);
  runInContext(OBSERVER, sandbox);
  const fire = (type: string, event: Record<string, unknown>) => {
    for (const entry of listeners.filter((item) => item.type === type)) entry.listener({ type, ...event });
  };
  return { sandbox, listeners, fire };
}

function button(testid: string, text: string) {
  const attributes: Record<string, string> = { 'data-testid': testid };
  return { tagName: 'BUTTON', textContent: text, getAttribute: (name: string) => attributes[name] ?? null };
}

it('no pointer events gives no report', () => {
  assert.equal(pointerReport([]), null);
});

it('the report gives the count and the first event target', () => {
  assert.equal(
    pointerReport([
      { type: 'pointerdown', target: 'button[data-testid=date-label] "Mon"' },
      { type: 'mousedown', target: 'button[data-testid=date-label] "Mon"' },
    ]),
    'keyboard-only test saw 2 pointer events; first was pointerdown on button[data-testid=date-label] "Mon"',
  );
  assert.equal(
    pointerReport([{ type: 'mousedown', target: 'div' }]),
    'keyboard-only test saw 1 pointer event; first was mousedown on div',
  );
});

it('the helper message names the helper', () => {
  assert.equal(
    pointerHelperMessage('click'),
    'click is not available in keyboard-only mode; drive the screen with keys',
  );
});

it('a pointer event log that is not a list is rejected', () => {
  assert.throws(() => parsePointerEvents('{}'), /not a list/);
  assert.throws(() => parsePointerEvents(null), /not a string/);
});

it('the page records trusted pointerdown and mousedown in the capture phase and ignores synthetic ones', () => {
  const session = storage();
  const page = load(session);
  assert.deepEqual(
    page.listeners.map((entry) => [entry.type, entry.capture]),
    [
      ['pointerdown', true],
      ['mousedown', true],
    ],
  );
  page.fire('pointerdown', { isTrusted: false, target: button('x', 'X') });
  assert.equal(session.getItem('__abPointerEvents'), null);
  page.fire('pointerdown', { isTrusted: true, target: button('date-label', 'Mon  Nov 9') });
  page.fire('mousedown', { isTrusted: true, target: button('date-label', 'Mon  Nov 9') });
  assert.deepEqual(parsePointerEvents(session.getItem('__abPointerEvents')), [
    { type: 'pointerdown', target: 'button[data-testid=date-label] "Mon Nov 9"' },
    { type: 'mousedown', target: 'button[data-testid=date-label] "Mon Nov 9"' },
  ]);
});

it('the log survives a page load because the script keeps it in session storage', () => {
  const session = storage();
  load(session).fire('mousedown', { isTrusted: true, target: button('a', 'A') });
  const reloaded = load(session);
  reloaded.fire('pointerdown', { isTrusted: true, target: button('b', 'B') });
  assert.deepEqual(
    parsePointerEvents(session.getItem('__abPointerEvents')).map((entry) => entry.type),
    ['mousedown', 'pointerdown'],
  );
});

function browserOn(session: ReturnType<typeof storage>) {
  const browser = new Browser('keyboard-only-unit', 'http://unit.invalid');
  const internal = browser as unknown as {
    client: { execute: (args: string[], timeout?: number, stdin?: string) => Promise<Record<string, unknown>> };
  };
  const page = { sessionStorage: session };
  const sandbox: Sandbox = { ...page };
  createContext(sandbox);
  internal.client.execute = async (args, _timeout, stdin) => {
    if (args[0] === 'eval' && stdin !== undefined) return { result: runInContext(stdin, sandbox) };
    return {};
  };
  return browser;
}

it('while keyboard-only is on the pointer helpers throw naming themselves, and off they do not', async () => {
  const browser = browserOn(storage());
  browser.assertPointerAllowed('click');
  await browser.startKeyboardOnly();
  for (const helper of ['click', 'dragTo', 'hover', 'focus', 'fill', 'mouseMove', 'mouseDown', 'mouseUp']) {
    assert.throws(() => browser.assertPointerAllowed(helper), new RegExp(`^Error: ${helper} is not available in keyboard-only mode`));
  }
  await assert.rejects(browser.mouseDown(), /mouseDown is not available in keyboard-only mode/);
  const target = browser.getByTestId('x');
  await assert.rejects(target.click(), /^Error: click is not available/);
  await assert.rejects(target.hover(), /^Error: hover is not available/);
  await assert.rejects(target.focus(), /^Error: focus is not available/);
  await assert.rejects(target.press('Enter'), /^Error: press is not available/);
  await assert.rejects(target.type('a'), /^Error: type is not available/);
  await assert.rejects(target.fill('a'), /^Error: fill is not available/);
  await assert.rejects(target.dragTo(target), /^Error: dragTo is not available/);
  await assert.rejects(browser.mouseMove(1, 1), /^Error: mouseMove is not available/);
  await assert.rejects(browser.mouseUp(), /^Error: mouseUp is not available/);
  await browser.endKeyboardOnly();
  browser.assertPointerAllowed('click');
});

it('ending keyboard-only fails with the count and first target when a pointer event was logged since it started', async () => {
  const session = storage();
  const browser = browserOn(session);
  session.setItem('__abPointerEvents', JSON.stringify([{ type: 'mousedown', target: 'stale' }]));
  await browser.startKeyboardOnly();
  await browser.endKeyboardOnly();
  await browser.startKeyboardOnly();
  session.setItem('__abPointerEvents', JSON.stringify([{ type: 'pointerdown', target: 'button "Go"' }]));
  await assert.rejects(browser.endKeyboardOnly(), /keyboard-only test saw 1 pointer event; first was pointerdown on button "Go"/);
});

function ran() {
  const session = storage();
  const browser = browserOn(session);
  const cleaned: string[] = [];
  const cleanup = () => [async () => void cleaned.push('cleaned')];
  return { session, browser, cleaned, cleanup };
}

it('a keyboard test whose body never starts the mode fails', async () => {
  const { browser, cleanup } = ran();
  await assert.rejects(runKeyboardTest(browser, 'quiet', async () => undefined, cleanup), /never started keyboard-only mode/);
});

it('a keyboard test that leaves a pointer event logged fails without calling the end check', async () => {
  const { browser, session, cleanup } = ran();
  const body = async () => {
    await browser.startKeyboardOnly();
    session.setItem('__abPointerEvents', JSON.stringify([{ type: 'pointerdown', target: 'button "Go"' }]));
  };
  await assert.rejects(runKeyboardTest(browser, 'clicky', body, cleanup), /saw 1 pointer event; first was pointerdown on button "Go"/);
});

it('a clean keyboard test passes and clean-up runs', async () => {
  const { browser, cleaned, cleanup } = ran();
  await runKeyboardTest(browser, 'clean', async () => browser.startKeyboardOnly(), cleanup);
  assert.deepEqual(cleaned, ['cleaned']);
  assert.equal(browser.keyboardOnlyActive(), false);
});

it('clean-up runs when the body throws and the body error is the one reported', async () => {
  const { browser, cleaned, cleanup } = ran();
  const body = async () => {
    await browser.startKeyboardOnly();
    throw new Error('step failed');
  };
  await assert.rejects(runKeyboardTest(browser, 'broken', body, cleanup), /step failed/);
  assert.deepEqual(cleaned, ['cleaned']);
});
