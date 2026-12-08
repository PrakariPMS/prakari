import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { LabPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-setup-labs', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const SEEDED_LAB = 'Dental Arts';
const MARISOL = 'Marisol Vega';
const PROMPT_LABS = 'Labs';
const PROMPT_NAME = 'Lab name';
const PROMPT_PHONE = 'Lab phone (optional)';
const PROMPT_TURNAROUND = 'Turnaround business days (1 to 60)';

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function toast() {
  return page.getByTestId('registration-toast');
}

function menuTitle() {
  return page.getByTestId('menu-title');
}

async function labs(): Promise<LabPayload[]> {
  const response = await pageJson(page, '/api/labs');
  assert.equal(response.status, 200);
  return response.body as LabPayload[];
}

async function openLabs(): Promise<void> {
  await pressSequence(page, ['Control+Space', 's', 'l']);
  await expect(menuTitle()).toHaveText(PROMPT_LABS);
}

async function postsSince(cursor: number): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/api/labs')).length;
}

async function requestsSince(cursor: number): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.url.includes('/api/labs')).length;
}

test('the office manager views configured labs, adds and updates a lab by keys, and the assistant sees it in r k s', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seeded = (await labs()).find((entry) => entry.name === SEEDED_LAB);
  assert.ok(seeded, `seeded lab ${SEEDED_LAB} not found`);

  await page.startKeyboardOnly();
  const labName = `Summit Lab ${letters(5)}`;

  await openLabs();
  await expect(page.getByTestId(`menu-row-${seeded.id}`)).toContainText(SEEDED_LAB);
  await expect(page.getByTestId(`menu-row-${seeded.id}`)).toContainText('312-555-0142');
  await expect(page.getByTestId(`menu-row-${seeded.id}`)).toContainText('10 business days');

  await page.press('a');
  await answer(page, PROMPT_NAME, labName);
  await answer(page, PROMPT_PHONE, '303-555-0188');
  await answer(page, PROMPT_TURNAROUND, '7');
  await confirmWithY(page, 'Add lab', `Add ${labName}, phone 303-555-0188, turnaround 7 business days?`);
  await expect(toast()).toHaveText(`Added ${labName} (7 business days).`);

  const added = (await labs()).find((entry) => entry.name === labName);
  assert.ok(added, `added lab ${labName} missing from GET /api/labs`);
  assert.equal(added.phone, '303-555-0188');
  assert.equal(added.turnaround_business_days, 7);
  assert.match(added.due_on, /^\d{4}-\d{2}-\d{2}$/);

  await openLabs();
  await expect(page.getByTestId(`menu-row-${added.id}`)).toContainText('303-555-0188');
  await expect(page.getByTestId(`menu-row-${added.id}`)).toContainText('7 business days');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), labName);
  await page.press('Enter');
  await expect(menuTitle()).toHaveText(PROMPT_PHONE);
  await page.press('Escape');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '303-555-0199');
  await page.press('Enter');
  await answer(page, PROMPT_TURNAROUND, '5');
  await confirmWithY(page, 'Update lab', `Update ${labName}: phone 303-555-0199, turnaround 5 business days?`);
  await expect(toast()).toHaveText(`Updated ${labName} (5 business days).`);

  const updated = (await labs()).find((entry) => entry.name === labName);
  assert.ok(updated, `updated lab ${labName} missing from GET /api/labs`);
  assert.equal(updated.id, added.id);
  assert.equal(updated.phone, '303-555-0199');
  assert.equal(updated.turnaround_business_days, 5);

  const keepCursor = await page.fetchCursor();
  await openLabs();
  await typeIntoFocused(page, page.getByTestId('menu-filter'), labName);
  await page.press('Enter');
  await expect(menuTitle()).toHaveText(PROMPT_PHONE);
  await page.press('Enter');
  await expect(menuTitle()).toHaveText(PROMPT_TURNAROUND);
  await page.press('Enter');
  await expect(menuTitle()).toHaveText('Update lab');
  await expect(page.getByTestId('menu-row-confirm')).toContainText(
    `Update ${labName}: phone 303-555-0199, turnaround 5 business days?`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(await postsSince(keepCursor), 0);

  await page.endKeyboardOnly();

  await openDayBook(page, DEMO_USERS.dentalAssistant);
  const marisolChart = await chartIdNamed(page, MARISOL);
  await page.open(`/#chart=${encodeURIComponent(marisolChart)}`);
  await expect(page.getByTestId('chart-patient')).toContainText(MARISOL);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'r', 'k', 's']);
  await expect(menuTitle()).toHaveText('Items to send');
  await page.press('1');
  await page.press('Enter');
  await expect(menuTitle()).toHaveText('Lab');
  const labRow = page.getByTestId(`menu-row-${added.id}`);
  await expect(labRow).toBeVisible();
  await expect(labRow).toContainText(labName);
  await expect(labRow).toContainText('5 business days');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

test('adding a lab with a blank name or turnaround outside 1 to 60 stops with the refusal sentence and posts nothing', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await openLabs();
  await page.press('a');
  await expect(menuTitle()).toHaveText(PROMPT_NAME);
  await page.press('Enter');
  await expect(toast()).toHaveText('Enter the name of the lab.');

  await openLabs();
  await page.press('a');
  await answer(page, PROMPT_NAME, `Zero Lab ${letters(4)}`);
  await answer(page, PROMPT_PHONE, '');
  await answer(page, PROMPT_TURNAROUND, '0');
  await expect(toast()).toHaveText('Turnaround must be 1 to 60 business days.');

  await openLabs();
  await page.press('a');
  await answer(page, PROMPT_NAME, `Slow Lab ${letters(4)}`);
  await answer(page, PROMPT_PHONE, '');
  await answer(page, PROMPT_TURNAROUND, '61');
  await expect(toast()).toHaveText('Turnaround must be 1 to 60 business days.');

  assert.equal(await postsSince(cursor), 0);
});

test('s l posts nothing when Escape cancels at the list, name, phone, turnaround or confirm', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await openLabs();
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await openLabs();
  await page.press('a');
  await expect(menuTitle()).toHaveText(PROMPT_NAME);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await openLabs();
  await page.press('a');
  await answer(page, PROMPT_NAME, `Cancel Lab ${letters(4)}`);
  await expect(menuTitle()).toHaveText(PROMPT_PHONE);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await openLabs();
  await page.press('a');
  await answer(page, PROMPT_NAME, `Cancel Lab ${letters(4)}`);
  await answer(page, PROMPT_PHONE, '');
  await expect(menuTitle()).toHaveText(PROMPT_TURNAROUND);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await openLabs();
  await page.press('a');
  await answer(page, PROMPT_NAME, `Cancel Lab ${letters(4)}`);
  await answer(page, PROMPT_PHONE, '');
  await answer(page, PROMPT_TURNAROUND, '4');
  await expect(menuTitle()).toHaveText('Add lab');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  assert.equal(await postsSince(cursor), 0);
});

test('roles without setup.catalog see s l dimmed naming setup.catalog and send no request', async () => {
  for (const userId of [DEMO_USERS.stockFrontDesk, DEMO_USERS.dentalAssistant]) {
    await openDayBook(page, userId);
    await page.startKeyboardOnly();
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 's']);
    const row = page.getByTestId('menu-row-setup.labs');
    await expect(row).toHaveClass(/dimmed/);
    await expect(row).toContainText('Needs practice catalog setup access');
    await page.press('l');
    await expect(menuTitle()).toHaveText('Setup');
    assert.equal(await requestsSince(cursor), 0);
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.endKeyboardOnly();
  }
  await page.startKeyboardOnly();
});
