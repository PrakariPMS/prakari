import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { undoWrites } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchRule } from './browser.ts';
import { chartIdNamed, delay, officeLocal, openChartAsClinician, pageJson, settleAndUndo, signInClinician } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { dayBookOf, openAt } from './emergency.ts';
import { liveBook, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-held-keys-confirm', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PINNED_CLOCK = '07:00';
const CHART_PATIENT = 'Marisol Vega';
const PERMISSIONS_HELD: FetchRule = { method: 'GET', urlIncludes: '/api/permissions', holdFirst: true, holdUntilReleased: true };
const CANCEL_KEYS = ['j', 'Control+Space', 'a', 'x', 's', 'Enter'];
const SIGN_OUT_CONFIRM = 'Sign out of Prakari?';
const SELECTED_CARD = '[data-testid="appointment-card"][aria-pressed="true"]';

function test(name: string, run: () => Promise<void>, cleanup: Array<() => Promise<void>> = []): void {
  it(name, () => runKeyboardTest(page, name, run, () => cleanup));
}

const undoCancelsOfThisPage = () => undoWrites(page, 0);

async function postsAfter(cursor: number): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

async function pressAll(keys: string[]): Promise<void> {
  for (const key of keys) await page.press(key);
}

async function openDayBookHeld(): Promise<{ first: AppointmentPayload; day: string; officeId: string }> {
  const opened = await openAt(page, DEMO_USERS.stockFrontDesk, PINNED_CLOCK, { rules: [PERMISSIONS_HELD] });
  await page.startKeyboardOnly();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  const first = (await liveBook(page)).appointments.find((visit) => visit.status !== 'cancelled');
  assert.ok(first?.allowed_actions.includes('cancel'));
  return { first, day: opened.day, officeId: opened.officeId };
}

async function statusOf(officeId: string, day: string, appointmentId: string): Promise<string | undefined> {
  const book = await dayBookOf(page, officeId, day);
  return book.appointments.find((visit) => visit.appointment_id === appointmentId)?.status;
}

async function openChartHeld(extraRules: FetchRule[] = []): Promise<string> {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, CHART_PATIENT);
  await page.setFetchRules([PERMISSIONS_HELD, ...extraRules]);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await page.reload();
  await page.startKeyboardOnly();
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveCount(0);
  return chartId;
}

test(
  'cancel keys and Enter typed while the day book reads its permissions stop at the confirmation and the visit stands',
  async () => {
    const { first, day, officeId } = await openDayBookHeld();
    const cursor = await page.fetchCursor();
    await pressAll(CANCEL_KEYS);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${first.patient_name} at`);
    await expect(page.getByTestId('menu-title')).toContainText('(schedule conflict)?');
    await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
    assert.deepEqual(await postsAfter(cursor), []);
    assert.equal(await statusOf(officeId, day, first.appointment_id), first.status);
    await page.press('Enter');
    await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
    await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${first.patient_name}`);
    await page.press('n');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal(await statusOf(officeId, day, first.appointment_id), undefined);
  },
  [undoCancelsOfThisPage],
);

test('sign-out keys and Enter typed while the chart loads stop at the sign-out confirmation and post nothing', async () => {
  await openChartHeld();
  const cursor = await page.fetchCursor();
  await pressAll(['Control+Space', 'q', 'Enter']);
  await page.releaseHold();
  await expect(page.getByTestId('menu-confirm')).toContainText(SIGN_OUT_CONFIRM);
  await expect(page.getByTestId('chart-patient')).toContainText(CHART_PATIENT);
  assert.deepEqual(await postsAfter(cursor), []);
  assert.equal((await pageJson(page, '/api/session')).ok, true);
  await page.press('Enter');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
});

const PERIO_PATIENT = 'Marisol Vega';
const DISCARD_TITLE = 'Discard readings';
const NETWORK_DOWN: FetchRule = { method: 'POST', urlIncludes: '/commands', failRequest: true, skipBodyIncludes: '"undo"' };
const STATE_HELD: FetchRule = { method: 'GET', urlIncludes: '/state', holdFirst: true, holdUntilReleased: true };
const TWO_UNSAVED = /^2 readings not saved\./;
let perioChartId = '';

async function markEveryPerioExamInError(): Promise<void> {
  await page.setFetchRules([]);
  await page.releaseHold();
  const day = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const base = `/api/charts/${encodeURIComponent(perioChartId)}`;
  const listed = await pageJson(page, `${base}/perio/exams?on=${day}`);
  for (const exam of listed.body as Array<{ id: string; status: string }>) {
    if (exam.status === 'entered_in_error') continue;
    const command = { command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' };
    await pageJson(page, `${base}/commands`, { method: 'POST', body: { idempotency_key: crypto.randomUUID(), commands: [command] } });
  }
}

async function pendingCells(): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('[data-pending="true"]')].map((element) => element.dataset.testid ?? ''),
  );
}

async function untilStateReadHeld(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.url.includes('/state') && !entry.done)) return;
    await delay(50);
  }
  throw new Error('the state read was not held');
}

async function twoUnsavedReadingsOnPerioGrid(): Promise<void> {
  await signInClinician(page);
  perioChartId = await chartIdNamed(page, PERIO_PATIENT);
  await markEveryPerioExamInError();
  await openChartAsClinician(page, PERIO_PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await untilRequestsSettle(page);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), '3 db');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-DB')).toBeFocused();
  await page.setFetchRules([NETWORK_DOWN]);
  await page.press('3');
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(TWO_UNSAVED);
  await page.press('Escape');
  await expect(page.locator('[data-testid^="perio-site-"]:focus')).toHaveCount(0);
}

test(
  'discard keys typed while the perio date step loads stop at the discard question, keep the readings, and a real y then discards them',
  async () => {
    await twoUnsavedReadingsOnPerioGrid();
    await page.setFetchRules([NETWORK_DOWN, STATE_HELD]);
    const cursor = await page.fetchCursor();
    await page.press('[');
    await untilStateReadHeld(cursor);
    await pressAll(['Control+Space', 'r', 'u', 'd', 'y']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText(DISCARD_TITLE);
    await expect(page.getByTestId('probe-unsaved')).toHaveText(TWO_UNSAVED);
    assert.deepEqual(await pendingCells(), ['perio-site-3-DB', 'perio-site-3-B']);
    assert.deepEqual(await postsAfter(cursor), []);
    await page.press('y');
    await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
    await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  },
  [markEveryPerioExamInError],
);

test('keys typed during the hold with no confirmation among them are replayed in full and in order', async () => {
  await openAt(page, DEMO_USERS.stockFrontDesk, PINNED_CLOCK);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.press('j');
  await expect(page.locator(SELECTED_CARD)).toHaveCount(1);
  const firstName = await page.getByTestId('panel-name').text();
  await page.reload();
  await page.setFetchRules([PERMISSIONS_HELD]);
  await page.reload();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  await expect(page.locator(SELECTED_CARD)).toHaveCount(0);
  await pressAll(['j', 'j', 'k', 'Control+Space', 'a']);
  await page.releaseHold();
  await expect(page.getByTestId('menu-row-appointment.cancel')).toBeVisible();
  await expect(page.getByTestId('menu-confirm')).toHaveCount(0);
  await expect(page.locator(SELECTED_CARD)).toHaveCount(1);
  await expect(page.getByTestId('panel-name')).toHaveText(firstName);
});

test('Tab typed after the cancel keys while the day book reads its permissions moves focus at once and the held keys still stop at the confirmation', async () => {
  const { first, day, officeId } = await openDayBookHeld();
  const cursor = await page.fetchCursor();
  const focusBefore = (await page.evalScript('document.activeElement?.outerHTML ?? ""')).result;
  await pressAll(CANCEL_KEYS);
  await page.press('Tab');
  await delay(300);
  assert.notEqual((await page.evalScript('document.activeElement?.outerHTML ?? ""')).result, focusBefore);
  await page.releaseHold();
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${first.patient_name} at`);
  assert.deepEqual(await postsAfter(cursor), []);
  assert.equal(await statusOf(officeId, day, first.appointment_id), first.status);
});

test(
  'a leading Esc with nothing held leaves the cancel keys and Enter typed after it stopping at the confirmation',
  async () => {
    const { first, day, officeId } = await openDayBookHeld();
    const cursor = await page.fetchCursor();
    await page.press('Escape');
    await pressAll(CANCEL_KEYS);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${first.patient_name} at`);
    assert.deepEqual(await postsAfter(cursor), []);
    assert.equal(await statusOf(officeId, day, first.appointment_id), first.status);
  },
  [undoCancelsOfThisPage],
);

test(
  'keys typed after the cancel keys and Enter are dropped at the confirmation and do not move the selection after it is dismissed',
  async () => {
    const { first } = await openDayBookHeld();
    await pressAll([...CANCEL_KEYS, 'j', 'j']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${first.patient_name} at`);
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.locator(SELECTED_CARD)).toHaveCount(1);
    await expect(page.getByTestId('panel-name')).toHaveText(first.patient_name);
  },
  [undoCancelsOfThisPage],
);

test(
  'no-show keys and Enter typed while the day book reads its permissions stop at the no-show confirmation and the visit stands',
  async () => {
    const opened = await openAt(page, DEMO_USERS.stockFrontDesk, PINNED_CLOCK, { rules: [PERMISSIONS_HELD] });
    await page.startKeyboardOnly();
    await expect(page.getByTestId('appointment-card').first()).toBeVisible();
    const visits = (await liveBook(page)).appointments
      .filter((visit) => visit.status !== 'cancelled')
      .sort((left, right) => left.starts_local.localeCompare(right.starts_local) || left.appointment_id.localeCompare(right.appointment_id));
    const last = visits[visits.length - 1];
    assert.ok(last?.allowed_actions.includes('no_show'));
    const cursor = await page.fetchCursor();
    await pressAll(['k', 'Control+Space', 'a', 'n', 'Enter']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-confirm')).toContainText(last.patient_name);
    assert.deepEqual(await postsAfter(cursor), []);
    assert.equal(await statusOf(opened.officeId, opened.day, last.appointment_id), last.status);
  },
  [undoCancelsOfThisPage],
);

test(
  'no-known-allergies keys and y typed while the chart loads stop at the question and post nothing',
  async () => {
    await openChartHeld();
    const cursor = await page.fetchCursor();
    await pressAll(['Control+Space', 'r', 'h', 'n', 'y']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('No known allergies');
    await expect(page.getByTestId('chart-patient')).toContainText(CHART_PATIENT);
    assert.deepEqual(await postsAfter(cursor), []);
  },
  [() => settleAndUndo(page, [])],
);

const STAGING_READ_HELD_MS = 300;
const STAGING_READ_LATE: FetchRule = {
  method: 'GET',
  urlIncludes: '/perio/staging-evidence',
  holdFirst: true,
  holdMs: STAGING_READ_HELD_MS,
};

async function seedTodayPerioExam(chartId: string): Promise<void> {
  const day = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_perio_readings',
          input: {
            chart_id: chartId,
            exam_on: day,
            entries: [{ teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 3, bleeding: null }],
          },
        },
      ],
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

test(
  'keys typed behind a staging evidence read that is not wrapped stop at the panel, post nothing, and the quick line and perio toggle take no trailing key',
  async () => {
    await signInClinician(page);
    perioChartId = await chartIdNamed(page, CHART_PATIENT);
    await markEveryPerioExamInError();
    await seedTodayPerioExam(perioChartId);
    await openChartHeld([STAGING_READ_LATE]);
    const cursor = await page.fetchCursor();
    await pressAll(['Control+Space', 'v', 'g', 's', '3', 'b', 'y', 'p']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toContainText('Staging evidence');
    assert.deepEqual(await postsAfter(cursor), []);
    await expect(page.getByTestId('perio-grid')).toHaveCount(0);
    assert.equal((await page.evalScript('document.querySelector("[data-testid=quick-line]")?.value ?? null')).result, '');
  },
  [markEveryPerioExamInError],
);

test('a key the menu does not take stops the replay so the row key after it runs nothing', async () => {
  await openDayBookHeld();
  await pressAll(['Control+Space', 'ArrowLeft', '?']);
  await page.releaseHold();
  await expect(page.getByTestId('menu-title')).toBeVisible();
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
});

test('screen keys typed after a menu row closed the menu are dropped and the selection does not move', async () => {
  await openDayBookHeld();
  await pressAll(['Control+Space', 'v', 'd', 'j', 'j']);
  await page.releaseHold();
  await expect(page.getByRole('button', { name: 'Switch to comfortable density' })).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.equal((await page.evalScript(`document.querySelectorAll('${SELECTED_CARD}').length`)).result, 0);
});
