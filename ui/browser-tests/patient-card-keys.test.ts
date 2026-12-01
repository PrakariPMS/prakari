import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { assertNoCommandPosts, bindChartTests, openMarisolChart, signIn } from './chart.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-patient-card-keys', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const keyboardTest = bindKeyboardTests(page);
const chartTest = bindChartTests(page);

async function openCard(): Promise<void> {
  await page.press('Control+Space');
  await page.press('p');
  await page.press('d');
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

async function openCardFromChart(): Promise<void> {
  await page.press('Control+k');
  await page.press('p');
  await page.press('d');
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

keyboardTest('keys pressed while the card is open on the day book change neither the current patient nor the selected visit', async () => {
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await makeCurrent(visit.patient_id);
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  await page.startKeyboardOnly();
  await openCard();
  for (const key of ['j', 'j', 'p', 'k']) await page.press(key);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', visit.patient_id);
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await page.press('j');
  await expect(page.getByTestId('panel-name')).toHaveCount(1);
});

keyboardTest('control k does not open the menu over the card and the card still closes with escape', async () => {
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await makeCurrent(visit.patient_id);
  await page.startKeyboardOnly();
  await openCard();
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('Escape');
});

chartTest('delete pressed while the card is open on the chart removes nothing and asks nothing', async () => {
  await openMarisolChart(page);
  const glyph = page.locator('[data-testid^="glyph-"]').first();
  await expect(glyph).toBeVisible();
  const entry = await glyph.attribute('data-entry');
  assert.ok(entry);
  const glyphs = await page.locator('[data-testid^="glyph-"]').count();
  await glyph.click();
  await page.getByTestId('chart').focus();
  await openCardFromChart();
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await page.press('Backspace');
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await page.locator('[data-testid^="glyph-"]').count(), glyphs);
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await page.press('Delete');
  await expect(page.getByTestId('command-menu')).toHaveAttribute('data-mode', 'input');
  await page.press('Escape');
});

async function holdRegistrationOf(patientId: string): Promise<number> {
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patientId}/registration`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  return page.fetchCursor();
}

async function releaseAndSettle(cursor: number, patientId: string): Promise<void> {
  await page.releaseHold();
  await waitForFetch(page, cursor, `/api/patients/${patientId}/registration`);
  await page.evalScript('new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
}

async function visitorsWithNames(): Promise<[AppointmentPayload, AppointmentPayload]> {
  const visits = (await liveBook(page)).appointments.filter((entry) => entry.status !== 'cancelled');
  const first = visits[0];
  const second = visits.find((entry) => entry.patient_id !== first.patient_id);
  assert.ok(first && second);
  return [first, second];
}

keyboardTest('a registration read that lands after another patient became current by keys opens no card and says nothing', async () => {
  await signIn(page);
  const [first, second] = await visitorsWithNames();
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  const cursor = await holdRegistrationOf(first.patient_id);
  try {
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.press('/');
    await expect(page.getByTestId('menu-filter')).toBeVisible();
    await typeIntoFocused(page, page.getByTestId('menu-filter'), second.patient_name);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(second.patient_name) })).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    for (let step = 0; step < 6 && (await page.getByTestId('command-menu').count()) > 0; step += 1) await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await releaseAndSettle(cursor, first.patient_id);
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
  } finally {
    await page.releaseHold();
  }
});

keyboardTest('a registration read that lands after a later open of the card showed it and Escape closed it does not reopen it, and a card opened after that still shows', async () => {
  await signIn(page);
  const [first] = await visitorsWithNames();
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  const cursor = await holdRegistrationOf(first.patient_id);
  try {
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await openCard();
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await releaseAndSettle(cursor, first.patient_id);
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await openCard();
    await expect(page.getByTestId('patient-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

keyboardTest('a card that opens while the command menu is open takes the keys, and Escape closes the card before the menu', async () => {
  await signIn(page);
  const [first] = await visitorsWithNames();
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  const cursor = await holdRegistrationOf(first.patient_id);
  try {
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.press('Control+Space');
    await expect(page.getByTestId('command-menu')).toBeVisible();
    const title = await page.getByTestId('menu-title').text();
    await releaseAndSettle(cursor, first.patient_id);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('command-menu')).toBeVisible();
    await page.press('g');
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toBeVisible();
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

keyboardTest('a failed registration read that lands after another patient became current opens no card and shows no toast', async () => {
  await signIn(page);
  const [first, second] = await visitorsWithNames();
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await page.setFetchRules([
    { urlIncludes: `/api/patients/${first.patient_id}/registration`, method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError('Registration unavailable.') },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.press('/');
    await expect(page.getByTestId('menu-filter')).toBeVisible();
    await typeIntoFocused(page, page.getByTestId('menu-filter'), second.patient_name);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(second.patient_name) })).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    for (let step = 0; step < 6 && (await page.getByTestId('command-menu').count()) > 0; step += 1) await page.press('Escape');
    await releaseAndSettle(cursor, first.patient_id);
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});
