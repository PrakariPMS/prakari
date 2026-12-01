import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { signIn } from './chart.ts';
import { OFFICE_TIMEZONE } from './environment.ts';

const browser = new Browser('prakari-environment', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await browser.reset();
});

after(async () => {
  await browser.close();
});

it('the test process runs in the office timezone', () => {
  assert.equal(process.env.TZ, OFFICE_TIMEZONE);
});

it('the page runs in the office timezone', async () => {
  await guard(browser, 'the page runs in the office timezone', async () => {
    await browser.open('/');
    const zone = await browser.evaluate(() => Intl.DateTimeFormat().resolvedOptions().timeZone);
    assert.equal(zone, OFFICE_TIMEZONE);
  });
});

it('a real pointer click during keyboard-only mode fails the closing assertion naming the target', async () => {
  await guard(browser, 'a real pointer click during keyboard-only mode fails', async () => {
    await signIn(browser);
    await browser.startKeyboardOnly();
    await browser.run(['click', '[data-testid="date-label"]']);
    await assert.rejects(
      browser.endKeyboardOnly(),
      /^Error: keyboard-only test saw 2 pointer events; first was pointerdown on span "[^"]*\d{4}"/,
    );
  });
});

it('keyboard activation of a button during keyboard-only mode is not a pointer event and the log survives a reload', async () => {
  await guard(browser, 'keyboard activation of a button is not a pointer event', async () => {
    await signIn(browser);
    const label = browser.getByTestId('date-label');
    const before = await label.attribute('data-date');
    await browser.getByRole('button', { name: 'Next day' }).focus();
    await browser.startKeyboardOnly();
    await browser.press('Enter');
    await label.matches(`result.found && result.node.getAttribute('data-date') !== ${JSON.stringify(before)}`);
    const afterEnter = await label.attribute('data-date');
    await browser.press('Enter');
    await label.matches(`result.found && result.node.getAttribute('data-date') !== ${JSON.stringify(afterEnter)}`);
    await browser.reload();
    await expect(browser.getByTestId('operatory-header')).toHaveCount(4);
    await browser.endKeyboardOnly();
  });
});

it('a pointer click before a reload is still reported after it', async () => {
  await guard(browser, 'a pointer click before a reload is still reported', async () => {
    await signIn(browser);
    await browser.startKeyboardOnly();
    await browser.run(['click', '[data-testid="date-label"]']);
    await browser.reload();
    await expect(browser.getByTestId('operatory-header')).toHaveCount(4);
    await assert.rejects(browser.endKeyboardOnly(), /saw 2 pointer events/);
  });
});

it('the click helper refuses to run during keyboard-only mode', async () => {
  await guard(browser, 'the click helper refuses to run during keyboard-only mode', async () => {
    await signIn(browser);
    await browser.startKeyboardOnly();
    await assert.rejects(browser.getByTestId('date-label').click(), /^Error: click is not available in keyboard-only mode/);
    await browser.endKeyboardOnly();
  });
});
