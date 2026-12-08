import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { BookingAppointmentTypePayload } from '../src/lib/api/types.ts';
import { clock, meridiem, minutesOfDay } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchRule } from './browser.ts';
import { pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { dayBookOf, finishBooking, findPatientByKeys, openAt, patientWithoutVisit } from './emergency.ts';
import { bindKeyboardTests, pressSequence, settledPostsTo, typeIntoFocused } from './keyboard.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-emergency-menu', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Wren Ashdown';
const EARLY = '06:32';
const NO_TYPE = 'No emergency visit type is set up.';

async function withNoEmergencyType(): Promise<void> {
  const response = await pageJson(page, '/api/offices');
  const offices = response.body as Array<{ id: string }>;
  const types = (await pageJson(page, `/api/appointment-types?office_id=${offices[0]?.id}`)).body as BookingAppointmentTypePayload[];
  assert.ok(types.some((type) => type.is_emergency));
  await page.setFetchRules([
    {
      urlIncludes: '/api/appointment-types',
      method: 'GET',
      respond: { status: 200, body: types.map((type) => ({ ...type, is_emergency: false })) },
    },
  ]);
  await page.reload();
  await page.waitUntilAll([page.getByTestId('operatory-header').probe('result.count > 0')], 'the day book');
}

test('with no emergency visit type the row is disabled with the sentence and pressing it starts nothing', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY);
  await withNoEmergencyType();
  await page.startKeyboardOnly();
  await findPatientByKeys(page, PATIENT);
  await expect(page.getByTestId('menu-row-patient.emergency')).toHaveClass(/disabled/);
  await expect(page.getByTestId('menu-reason-patient.emergency')).toHaveText(NO_TYPE);
  const cursor = await page.fetchCursor();
  await page.press('g');
  await expect(page.getByTestId('menu-row-patient.emergency')).toBeVisible();
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /booking-providers|day-book|\/api\/appointments/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('a user without schedule.book sees the row dimmed naming the permission and nothing is read or posted', async () => {
  await openAt(page, DEMO_USERS.frontDesk, EARLY, {
    rules: [{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'schedule.book' }],
  });
  await page.startKeyboardOnly();
  await findPatientByKeys(page, PATIENT);
  await expect(page.getByTestId('menu-row-patient.emergency')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.emergency')).toContainText('Needs appointment booking access');
  const cursor = await page.fetchCursor();
  await page.press('g');
  await expect(page.locator('.denied')).toContainText('schedule.book');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /booking-providers|day-book|\/api\/appointments/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('with no current patient the row is disabled asking for a patient first', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-reason-patient.emergency')).toHaveText('Find a patient first');
});

const CHART_TIMES = [
  { time: '06:32', minutes: 30, completes: true },
  { time: '10:02', minutes: 30, completes: false },
  { time: '15:32', minutes: 30, completes: false },
  { time: '23:40', minutes: 30, completes: true },
  { time: '23:57', minutes: 30, completes: true },
];

for (const pinned of CHART_TIMES) {
  test(`from the chart at ${pinned.time} the visit is booked, the chart re-reads its visit and only then the toast appears`, async () => {
    await bookFromChart(pinned);
  });
}

async function bookFromChart(pinned: { time: string; minutes: number; completes: boolean }): Promise<void> {
  const opened = await openAt(page, DEMO_USERS.clinician, pinned.time);
  const patient = await patientWithoutVisit(page, opened);
  await page.open(`/#chart=${encodeURIComponent(patient.chartId)}`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await expect(page.getByTestId('banner-visit')).toHaveText('No visit today');
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.setFetchRules([
    ...(await currentSessionRules(opened)),
    { urlIncludes: '/today-visit', method: 'GET', holdFirst: true, holdUntilReleased: true },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    const posted = await finishBooking(page, cursor);
    const booked = JSON.parse(posted.responseBody) as { appointment_id: string };
    await waitForHeldVisitRead(cursor);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByTestId('banner-visit')).toHaveText('No visit today');
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(
      new RegExp(`^Booked emergency visit for ${patient.name}\\.( Outside preference zone: .+\\.)?$`),
    );
    const shown = await page.getByTestId('banner-visit').attribute('title');
    const startsLocal = (JSON.parse(posted.requestBody) as { starts_local: string }).starts_local;
    const minutes = minutesOfDay(startsLocal.slice(0, 10), startsLocal);
    assert.ok(shown?.startsWith(`${clock(minutes)} ${meridiem(minutes)} · `), shown ?? 'no title');
    assert.ok(shown?.includes(` · Emergency · ${pinned.minutes} min`), shown ?? 'no title');
    assert.equal((JSON.parse(posted.requestBody) as { minutes: number }).minutes, pinned.minutes);
    const read = await pageJson(page, `/api/charts/${patient.chartId}/today-visit`);
    assert.equal((read.body as { appointment_id: string }).appointment_id, booked.appointment_id);
    assert.equal((await dayBookOf(page, opened.officeId, opened.day)).appointments.some((visit) => visit.appointment_id === booked.appointment_id), true);
    if (!pinned.completes) return;
    const completed = await page.fetchCursor();
    await page.press('Space');
    await typeIntoFocused(page, page.getByTestId('quick-line'), 'd 5 x');
    await page.press('Enter');
    const [completion] = await settledPostsTo(page, completed, /\/commands$/, 1);
    assert.equal(completion?.ok, true, completion?.responseBody);
    const sentCommand = (JSON.parse(completion.requestBody) as { commands: Array<{ command: string; input: { appointment_id?: string } }> }).commands[0];
    assert.equal(sentCommand?.command, 'record_completed_procedure');
    assert.equal(sentCommand?.input.appointment_id, booked.appointment_id);
    const onVisit = (await dayBookOf(page, opened.officeId, opened.day)).appointments.find((visit) => visit.appointment_id === booked.appointment_id);
    assert.equal(onVisit?.procedure_codes.length, 1);
    const [code] = onVisit?.procedure_codes ?? [];
    assert.ok(code);
    await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', new RegExp(code));
    await page.press('Escape');
    await page.press('Escape');
    await page.pressUndo();
    for (let attempt = 0; attempt < 50; attempt += 1) {
      const left = (await dayBookOf(page, opened.officeId, opened.day)).appointments.find((visit) => visit.appointment_id === booked.appointment_id);
      if (left?.procedure_codes.length === 0) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    const left = (await dayBookOf(page, opened.officeId, opened.day)).appointments.find((visit) => visit.appointment_id === booked.appointment_id);
    assert.deepEqual(left?.procedure_codes, []);
  } finally {
    await page.releaseHold();
  }
}

async function currentSessionRules(opened: { providerId: string | null }): Promise<FetchRule[]> {
  const session = await pageJson(page, '/api/session');
  return [{ urlIncludes: '/api/session', method: 'GET', respond: { body: { ...(session.body as object), provider_id: opened.providerId } } }];
}

async function waitForHeldVisitRead(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const held = (await page.fetchLog()).slice(cursor).some((entry) => entry.method === 'GET' && entry.url.includes('/today-visit') && !entry.done);
    if (held) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error('the chart never re-read its visit');
}

test('a failed read of the appointment types shows the list could not be loaded and starts nothing', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY, {
    rules: [{ urlIncludes: '/api/appointment-types', method: 'GET', respond: internalError() }],
  });
  await page.startKeyboardOnly();
  await findPatientByKeys(page, PATIENT);
  await expect(page.getByTestId('menu-row-patient.emergency')).not.toHaveClass(/disabled/);
  const cursor = await page.fetchCursor();
  await page.press('g');
  await expect(page.getByTestId('registration-toast')).toHaveText('The list could not be loaded.');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /booking-providers|day-book|\/api\/appointments$/.test(entry.url));
  assert.deepEqual(touched, []);
});
