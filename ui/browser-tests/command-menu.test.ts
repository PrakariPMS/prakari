import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import type { AppointmentPayload, DayBookPayload, PermissionsPayload } from '../src/lib/api/types.ts';

const page = new Browser('prakari-command-menu', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => { await page.reset(); });
after(async () => { await page.close(); });

function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
  it(name, async () => {
    const cursor = await page.fetchCursor();
    try {
      await guard(page, name, () => run({ page }));
    } finally {
      await undoWrites(page, cursor);
    }
  });
}

async function liveBook(page: Browser): Promise<DayBookPayload> {
  await page.waitForFunction('globalThis.__abDayBook !== undefined');
  const result = await page.evalScript('globalThis.__abDayBook');
  return result.result as DayBookPayload;
}

async function visitWith(page: Browser, action: string): Promise<AppointmentPayload> {
  const visit = (await liveBook(page)).appointments.find((entry) => entry.allowed_actions.some((allowed) => allowed === action) && (!['arrive', 'reschedule'].includes(action) || entry.flow === null));
  assert.ok(visit, `no visit allowing ${action}`);
  return visit;
}

function visitCard(page: Browser, visit: AppointmentPayload | RegExp, privacy = false) {
  if (visit instanceof RegExp) return page.getByRole('button', { name: visit });
  const name = privacy ? visit.patient_name.replace(/^(\S)\S*/, '$1.') : visit.patient_name;
  return page.getByRole('button', { name: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')},`) });
}

async function selectLiveVisit(page: Browser, visit: AppointmentPayload, privacy = false) {
  await visitCard(page, visit, privacy).click();
  await page.getByTestId('daybook-bar').locator('.brand').click();
}

async function billingSignIn(page: Browser): Promise<PermissionsPayload> {
  await page.signInAs(DEMO_USERS.billing);
  await page.open('/');
  if (page.hasFetchRules()) await page.reload();
  await page.waitForPermissions();
  const entry = await waitForFetch(page, 0, '/api/permissions');
  return JSON.parse(entry.responseBody) as PermissionsPayload;
}

function nextIso(iso: string): string {
  const [year, month, day] = iso.split('-').map(Number);
  const shifted = new Date(Date.UTC(year, month - 1, day + 1));
  return shifted.toISOString().slice(0, 10);
}

async function dateOf(page: Browser) {
  return page.getByTestId('date-label').attribute('data-date');
}

test('command or control k opens the menu', async ({ page }) => {
  await signIn(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await page.locator('#office-select').focus();
  await page.press('Control+k');
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await page.press('Meta+k');
  await expect(menu).toBeVisible();
});

test('control space opens the menu, the same keys on every platform', async ({ page }) => {
  await signIn(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await page.locator('#office-select').focus();
  await page.press('Control+Space');
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
});

test('j selects the next visit in time order, and bracket keys change the day', async ({ page }) => {
  await signIn(page);
  const before = await dateOf(page);
  assert.ok(before);
  const visits = (await liveBook(page)).appointments.filter((entry) => entry.status !== 'cancelled');
  assert.ok(visits.length >= 2);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('j');
  await expect(page.getByTestId('panel-name')).toHaveText(visits[0].patient_name);
  await expect(visitCard(page, visits[0])).toHaveAttribute('aria-pressed', 'true');
  await page.press('j');
  await expect(page.getByTestId('panel-name')).toHaveText(visits[1].patient_name);
  await expect(visitCard(page, visits[1])).toHaveAttribute('aria-pressed', 'true');
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press(']');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextIso(before ?? ''));
  await page.press('[');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', before ?? '');
});

test('question mark lists find patient on f and slash', async ({ page }) => {
  await signIn(page);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('?');
  const list = page.getByRole('dialog', { name: 'Keybindings' });
  await expect(list).toBeVisible();
  const find = list.locator('[data-path="f"]');
  await expect(find).toBeVisible();
  await expect(find).toContainText('Find patient');
  await find.locator('kbd').matches("result.nodes.filter((node) => /^f$/.test(normalize(node.textContent)) && shown(node)).length === 1");
  await find.locator('kbd').matches("result.nodes.filter((node) => node.textContent.trim() === '/' && shown(node)).length === 1");
  await page.press('/');
  await expect(page.getByTestId('key-filter')).toHaveValue('/');
  await expect(find).toBeVisible();
  await expect(list.locator('[data-path="g n"]')).toHaveCount(0);
  await page.press('Backspace');
  await expect(page.getByTestId('key-filter')).toHaveValue('');
  await expect(list.locator('[data-path="g n"]')).toBeVisible();
  await expect(find).toBeVisible();
});

test('hash menu view opens view on load and on hashchange, and hash menu nope opens nothing', async ({ page }) => {
  await signIn(page);
  await page.evaluate(() => {
    window.location.hash = 'menu=view';
  });
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expect(page.getByTestId('menu-row-view.density')).toBeVisible();
  await page.reload();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await page.open('/#menu=nope');
  await page.reload();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await page.evaluate(() => {
    window.location.hash = 'menu=nope';
  });
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

async function openFind(page: Browser) {
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
}

function menu(page: Browser) {
  return page.getByRole('dialog', { name: 'Command menu' });
}

test('choosing a patient and n moves the day book to that visit and selects it', async ({ page }) => {
  await signIn(page);
  const before = await dateOf(page);
  assert.ok(before);
  await openFind(page);
  await page.pressText('Marchetti');
  const row = menu(page).getByRole('button', { name: /Tobias Marchetti/ });
  await expect(row).toContainText(`C-1017 · ${nextIso(before ?? '')}`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.next')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextIso(before ?? ''));
  await expect(page.getByTestId('panel-name')).toHaveText('Tobias Marchetti');
  await expect(page.getByRole('button', { name: /^Tobias Marchetti,/ })).toHaveAttribute('aria-pressed', 'true');
  await expect(menu(page)).toHaveCount(0);
});

test('c opens the chart screen for the chosen patient', async ({ page }) => {
  await signIn(page);
  await openFind(page);
  await page.pressText('Marisol');
  await expect(menu(page).getByRole('button', { name: /Marisol Vega/ })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await expect(page.getByTestId('menu-filter')).toHaveValue('Marisol');
  await expect(menu(page).getByRole('button', { name: /Marisol Vega/ })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await page.press('c');
  await page.waitForFunction('/#chart=/.test(window.location.href)');
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('tooth-14')).toBeVisible();
});

test('control space on a focused button opens the menu and does not press the button', async ({ page }) => {
  await signIn(page);
  const before = await dateOf(page);
  assert.ok(before);
  await page.getByRole('button', { name: 'Next day' }).focus();
  await page.press('Control+Space');
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toBeVisible();
  await page.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', before ?? '');
});

test('bare space on the day book opens no menu and presses a focused button like any other key', async ({ page }) => {
  await signIn(page);
  const before = await dateOf(page);
  assert.ok(before);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('Space');
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Next day' }).focus();
  await page.press('Space');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextIso(before ?? ''));
  await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
});

async function selectVisit(page: Browser, name: RegExp) {
  await page.getByRole('button', { name }).click();
  await page.getByTestId('daybook-bar').locator('.brand').click();
}

test('control space a s shows In chair', async ({ page }) => {
  await signIn(page);
  const visit = await visitWith(page, 'arrive');
  const card = visitCard(page, visit);
  await selectLiveVisit(page, visit);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('r');
  await expect(card).toContainText(/Waiting · \d+m/);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('Control+Space');
  await page.press('a');
  await page.press('s');
  await expect(card).toContainText('In chair');
  await expect(card).toHaveClass(/ring/);
  await page.getByTestId('appointment-toast-undo').click();
  await expect(card).toContainText(/Waiting · \d+m/);
  await page.getByTestId('appointment-undo').click();
  await expect(card).not.toContainText('Waiting');
  await expect(card).not.toContainText('In chair');
});

test('control space a x asks to confirm then removes the card and undo restores it', async ({ page }) => {
  await signIn(page);
  const visit = await visitWith(page, 'cancel');
  const card = visitCard(page, visit);
  await selectLiveVisit(page, visit);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${visit.patient_name} at`);
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Enter');
  await expect(card).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${visit.patient_name}`);
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
  await page.getByTestId('appointment-toast-undo').click();
  await expect(card).toBeVisible();
});

test('a forced slot conflict names the patient and Show selects that card, and with privacy on shows the masked name', async ({ page }) => {
  await signIn(page);
  const book = await liveBook(page);
  const actor = await visitWith(page, 'arrive');
  const holder = book.appointments.find((card) => card.appointment_id !== actor.appointment_id && card.operatory_id !== null);
  assert.ok(holder);
  await page.setFetchRules([{ urlIncludes: '/arrive', method: 'POST', respond: {
    status: 409,
    body: { error: 'slot_conflict', message: 'That time is no longer free.', conflicts: [{
      role: 'operatory', appointment_id: holder.appointment_id, patient_name: holder.patient_name,
      starts_local: holder.starts_local, ends_local: holder.ends_local, office_id: book.office_id,
    }] },
  } }]);
  await selectLiveVisit(page, actor, false);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('r');
  const toast = page.getByTestId('appointment-toast');
  await expect(toast).toContainText(holder.patient_name);
  await expect(toast).toContainText('holds the chair');
  await expect(toast).not.toContainText(holder?.appointment_id ?? 'missing');
  await page.getByTestId('appointment-toast-show').click();
  await expect(visitCard(page, holder)).toHaveAttribute('aria-pressed', 'true');
  await expect(visitCard(page, actor)).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('panel-name')).toHaveText(holder.patient_name);
  await page.getByRole('button', { name: 'Privacy view' }).click();
  await expect(page.getByRole('button', { name: 'Privacy view' })).toHaveAttribute('aria-pressed', 'true');
  await selectLiveVisit(page, actor, true);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('r');
  const masked = page.getByTestId('appointment-toast');
  await expect(masked).toContainText(holder.patient_name.replace(/^(\S)\S*/, '$1.'));
  await expect(masked).toContainText('holds the chair');
  await expect(masked).not.toContainText(holder.patient_name);
});

test('a billing user without chart view breaks glass for the selected visit and the chart row enables', async ({
  page,
}) => {
  const payload = await billingSignIn(page);
  assert.equal(payload.held.includes('chart.view'), false);
  assert.equal(payload.held.includes('breakglass.use'), true);
  assert.equal(payload.break_glass_grants.includes('chart.view'), true);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  const visit = (await liveBook(page)).appointments.find((entry) => !payload.break_glass_patients.includes(entry.patient_id));
  assert.ok(visit);
  await selectLiveVisit(page, visit);
  await page.press('Control+Space');
  await page.press('g');
  const chart = page.getByTestId('menu-row-goto.chart');
  await expect(chart).toBeVisible();
  await expect(chart).toHaveClass(/dimmed/);
  await expect(chart).toContainText('Needs chart access');
  await page.press('c');
  await expect(menu(page).getByRole('status')).toContainText('Needs chart access');
  const glass = page.getByTestId('menu-row-break-glass');
  await expect(glass).toBeVisible();
  await expect(glass).toContainText('Break glass');
  await page.press('b');
  await expect(page.getByTestId('menu-row-patient_on_phone')).toBeVisible();
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Note');
  await page.pressText('Patient called about today');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const opened = await waitForFetch(page, cursor, '/break-glass', 'POST');
  assert.equal(opened.ok, true);
  await expect(page.getByTestId('appointment-toast')).toHaveText(/^Break glass open until \d{1,2}:\d{2} (AM|PM)\s*$/);
  await expect(page.getByTestId('appointment-toast-undo')).toHaveCount(0);
  await expect(chart).toBeVisible();
  await expect(chart).not.toHaveClass(/dimmed/);
  await expect(chart).not.toContainText('Needs chart access');
});

test('control space o 6 highlights 60 minute gaps and the pill removes them', async ({ page }) => {
  await signIn(page);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  const cursor = await page.fetchCursor();
  await page.press('Control+Space');
  await page.press('o');
  await page.press('6');
  const openings = await waitForFetch(page, cursor, '/api/openings?');
  assert.equal(new URL(openings.url, page.baseURL).searchParams.get('minutes'), '60');
  const pill = page.getByTestId('opening-filter');
  await expect(pill).toBeVisible();
  await expect(pill).toContainText('60 min');
  await expect(pill).toHaveAttribute('data-minutes', '60');
  await expect(page.getByTestId('opening-gap').first()).toBeVisible();
  await page.press('Control+Space');
  await page.press('o');
  await expect(page.getByTestId('menu-row-opening.60')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('menu-row-opening.30')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('menu-row-opening.90')).toHaveAttribute('aria-pressed', 'false');
  await page.press('Escape');
  await page.press('Escape');
  await page.getByTestId('opening-filter-remove').click();
  await expect(pill).toHaveCount(0);
  await expect(page.getByTestId('opening-gap')).toHaveCount(0);
});

function slotRows(page: Browser) {
  return menu(page).locator('[data-testid^="menu-row-slot:"]');
}

async function openReschedule(page: Browser, name: RegExp) {
  const cursor = await page.fetchCursor();
  await selectVisit(page, name);
  await page.press('Control+Space');
  await page.press('a');
  await page.press('m');
  await waitForFetch(page, cursor, '/api/booking-openings?');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(slotRows(page).first()).toBeVisible();
}

function placedLabel(label: string | null): string {
  return (label ?? '').replace(/, selected$/, '');
}

async function showDate(page: Browser, iso: string) {
  for (let step = 0; step < 21; step += 1) {
    const shown = await dateOf(page);
    if (shown === iso) return;
    await page.getByTestId('daybook-bar').locator('.brand').click();
    await page.press(shown !== null && shown > iso ? '[' : ']');
    await page.getByTestId('date-label').matches(`result.found && result.node.getAttribute('data-date') !== ${JSON.stringify(shown ?? '')}`);
  }
  throw new Error('could not show ' + iso);
}

test('a m moves the visit and undo posts that event id and puts the card back', async ({ page }) => {
  await signIn(page);
  const cleanupCursor = await page.fetchCursor();
  try {
    const card = visitCard(page, /^Amara Castellanos,/);
    await openReschedule(page, /^Amara Castellanos,/);
    const home = (await dateOf(page)) ?? '';
    const rows = slotRows(page);
    await expect(rows.first()).toBeVisible();
    const before = await card.attribute('aria-label');
    const cursor = await page.fetchCursor();
    await rows.first().click();
    const response = await waitForFetch(page, cursor, '/reschedule', 'POST');
    const payload = JSON.parse(response.responseBody) as { event_id: string };
    await expect(page.getByTestId('appointment-toast')).toBeVisible();
    await expect(card).toBeVisible();
    await card.matches(`result.found && result.node.getAttribute('aria-label') !== ${JSON.stringify(before ?? '')}`);
    const undoCursor = await page.fetchCursor();
    await page.getByTestId('appointment-toast-undo').click();
    const undone = await waitForFetch(page, undoCursor, '/undo', 'POST');
    assert.equal((JSON.parse(undone.requestBody) as { event_id: string }).event_id, payload.event_id);
    await showDate(page, home);
    await card.matches(`result.found && (result.node.getAttribute('aria-label') || '').replace(/, selected$/, '') === ${JSON.stringify(placedLabel(before))}`);
  } finally {
    await undoWrites(page, cleanupCursor);
  }
});

