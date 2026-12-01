import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchRule } from './browser.ts';
import { delay, pageJson, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import type { BookingProvidersPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { dayBookOf, findPatientByKeys, openAt, type Opened, patientIdNamed, providersFor } from './emergency.ts';
import { bindKeyboardTests, pressSequence, selectVisitWithKeys, untilRequestsSettle, visitNamed } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-fast-input-writes', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PROVIDERS = '/api/booking-providers';
const APPOINTMENTS = '/api/appointments';
const EARLY = '06:32';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';

async function holdProviders(): Promise<void> {
  await page.setFetchRules([{ method: 'GET', urlIncludes: PROVIDERS, holdFirst: true, holdUntilReleased: true }]);
}

async function appointmentPosts(cursor: number): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes(APPOINTMENTS))
    .map((entry) => entry.url);
}

async function pinnedSessionRule(): Promise<FetchRule> {
  const session = await pageJson(page, '/api/session');
  return { urlIncludes: '/api/session', method: 'GET', respond: { body: session.body } };
}

async function openAtEarly(): Promise<void> {
  await openAt(page, DEMO_USERS.clinician, EARLY, {
    rules: [{ method: 'GET', urlIncludes: PROVIDERS, holdFirst: true, holdUntilReleased: true }],
  });
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Wren Ashdown');
  assert.equal(await page.holdUsed(), false);
}

test('two Enters typed while the emergency providers read is held stop at the chair step, post nothing, and a fresh Enter books', async () => {
  await openAtEarly();
  await expect(page.getByTestId('menu-row-patient.emergency')).toBeVisible();
  const cursor = await page.fetchCursor();
  try {
    await page.press('g');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Enter');
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    assert.deepEqual(await appointmentPosts(cursor), []);
    await page.press('Enter');
    await waitForFetch(page, cursor, APPOINTMENTS, 'POST');
    assert.equal((await appointmentPosts(cursor)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('three Enters typed while the booking providers read is held stop at the opening step, post nothing, and a fresh Enter books', async () => {
  await openAtEarly();
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await pressSequence(page, ['Enter', 'Enter', 'Enter']);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
    assert.deepEqual(await appointmentPosts(cursor), []);
    await page.press('Enter');
    await waitForFetch(page, cursor, APPOINTMENTS, 'POST');
    assert.equal((await appointmentPosts(cursor)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('an Enter typed while the reschedule providers read is held stops at the opening step, moves nothing, and a fresh Enter reschedules', async () => {
  await signIn(page);
  const visit = await visitNamed(page, 'Owen Mbeki', 'reschedule');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await holdProviders();
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'a', 'm']);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
    assert.deepEqual(await appointmentPosts(cursor), []);
    await page.press('Enter');
    await waitForFetch(page, cursor, `${APPOINTMENTS}/${visit.appointment_id}/reschedule`, 'POST');
    assert.equal((await appointmentPosts(cursor)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

const APPOINTMENT_TYPES = '/api/appointment-types?';
const DAY_BOOK = '/api/day-book?';
const OFFICES = '/api/offices';
const ISSUED_TIMEOUT_MS = waitDeadline();
const ISSUED_POLL_MS = 50;
const PATIENTS = '/api/patients';

async function issued(cursor: number, path: string): Promise<void> {
  const deadline = Date.now() + ISSUED_TIMEOUT_MS;
  while (Date.now() < deadline) {
    if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path))) return;
    await delay(ISSUED_POLL_MS);
  }
  throw new Error(`${path} was never requested`);
}

async function openAtEarlyWith(rules: FetchRule[]): Promise<Opened> {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY, { rules });
  await page.releaseHold();
  await untilRequestsSettle(page);
  await page.evalScript('(() => { globalThis.__abReleaseHold = false; globalThis.__abHoldUsed = false; return true; })()');
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Wren Ashdown');
  await expect(page.getByTestId('menu-row-patient.emergency')).toBeVisible();
  return opened;
}

async function postedBodies(cursor: number): Promise<Array<{ provider_id: string; operatory_id: string }>> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes(APPOINTMENTS))
    .map((entry) => JSON.parse(entry.requestBody) as { provider_id: string; operatory_id: string });
}

test('while the emergency types read is held the bar shows working, and the provider step shows after release', async () => {
  await openAtEarlyWith([{ method: 'GET', urlIncludes: APPOINTMENT_TYPES, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('g');
    await issued(cursor, APPOINTMENT_TYPES);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    assert.deepEqual(await appointmentPosts(cursor), []);
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

test('two Enters typed while the providers read of an emergency with a single provider is held stop at the chair step, and a fresh Enter books that provider', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const listed = await providersFor(page, opened, await patientIdNamed(page, 'Wren Ashdown'));
  assert.ok(listed.providers.length > 1);
  const only = listed.providers[listed.providers.length - 1];
  const single: BookingProvidersPayload = { ...listed, providers: [only] };
  await page.setFetchRules([
    await pinnedSessionRule(),
    { method: 'GET', urlIncludes: PROVIDERS, holdFirst: true, holdUntilReleased: true, respond: { status: 200, body: single } },
  ]);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Wren Ashdown');
  const cursor = await page.fetchCursor();
  try {
    await page.press('g');
    await issued(cursor, PROVIDERS);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Enter');
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    assert.deepEqual(await appointmentPosts(cursor), []);
    await page.press('Enter');
    await waitForFetch(page, cursor, APPOINTMENTS, 'POST');
    assert.deepEqual((await postedBodies(cursor)).map((body) => body.provider_id), [only?.id]);
  } finally {
    await page.releaseHold();
  }
});

test('two Enters typed while the day book read of an emergency with a single chair is held stop at the chair step, and a fresh Enter books that chair', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const real: DayBookPayload = await dayBookOf(page, opened.officeId, opened.day);
  const chair = real.operatories.find((operatory) => operatory.kind === 'chair');
  assert.ok(chair);
  const single: DayBookPayload = { ...real, operatories: [chair], appointments: [], blockouts: [] };
  await page.setFetchRules([
    await pinnedSessionRule(),
    { method: 'GET', urlIncludes: DAY_BOOK, holdFirst: true, holdUntilReleased: true, respond: { status: 200, body: single } },
  ]);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Wren Ashdown');
  const cursor = await page.fetchCursor();
  try {
    await page.press('g');
    await issued(cursor, DAY_BOOK);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Enter');
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    await expect(page.locator('[data-testid^="menu-row-"][data-testid$="' + chair.id + '"]')).toHaveCount(1);
    assert.deepEqual(await appointmentPosts(cursor), []);
    await page.press('Enter');
    await waitForFetch(page, cursor, APPOINTMENTS, 'POST');
    assert.deepEqual((await postedBodies(cursor)).map((body) => body.operatory_id), [chair.id]);
  } finally {
    await page.releaseHold();
  }
});

test('a name typed while the offices read behind Register is held answers the Name step after release, and nothing is registered', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await page.setFetchRules([{ method: 'GET', urlIncludes: OFFICES, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'r']);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.pressText('A B');
    await page.press('Enter');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Birth date');
    assert.deepEqual(
      (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes(PATIENTS)),
      [],
    );
  } finally {
    await page.releaseHold();
  }
  await page.press('Escape');
});

const PERSONS = '/api/persons';

async function postsToPatients(cursor: number): Promise<number> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes(PATIENTS)).length;
}

test('a person pick and a y typed while the guardian search behind Register is held stop at the Confirm sentence, register nobody, and a fresh y registers', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'r']);
  for (const [title, text] of [
    ['Name', 'Bo Quill'],
    ['Birth date', '1984-03-09'],
    ['Mobile', ''],
  ]) {
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    await page.pressText(text);
    await page.press('Enter');
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Responsible party');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Find a person');
  await page.setFetchRules([{ method: 'GET', urlIncludes: PERSONS, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.pressText('Ashdown');
    await page.press('Enter');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('1');
    await page.press('y');
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('How did they hear about us?');
    assert.equal(await postsToPatients(cursor), 0);
    await expect(page.getByTestId('menu-filter')).toHaveValue('y');
    await page.press('Backspace');
    await page.press('n');
    await expect(page.getByTestId('menu-row-register')).toContainText(
      'Register Bo Quill, born 1984-03-09, no mobile, responsible: Wren Ashdown, source not asked?',
    );
    assert.equal(await postsToPatients(cursor), 0);
    await page.press('y');
    await expect(page.getByTestId('registration-toast')).toHaveText('Registered Bo Quill.');
    assert.equal(await postsToPatients(cursor), 1);
  } finally {
    await page.releaseHold();
  }
});
