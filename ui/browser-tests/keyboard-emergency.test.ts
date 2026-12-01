import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { BookAppointmentRequest } from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  EMERGENCY_TYPE_ID,
  bookEmergency,
  dayBookOf,
  finishBooking,
  findPatientByKeys,
  heldChairs,
  heldChairsAcrossMidnight,
  highlightedRowId,
  openAt,
  type Opened,
  patientIdNamed,
  providerBusy,
  providersFor,
  refuseBookings,
  rowIds,
} from './emergency.ts';
import { bindKeyboardTests, liveBook, settledPostsTo, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-emergency', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Wren Ashdown';
const OTHER_PATIENT = 'Marisol Vega';
const EARLY = '06:32';
const EARLY_START = '06:30';
const POSTS = /\/api\/appointments$/;
const SENTENCE_CONFLICT = / is already committed\.$/;

type Posted = BookAppointmentRequest & { double_booking_override?: string };

function body(entry: { requestBody: string }): Posted {
  return JSON.parse(entry.requestBody) as Posted;
}

async function openEmergencyFlow(name: string): Promise<void> {
  await findPatientByKeys(page, name);
  await expect(page.getByTestId('menu-row-patient.emergency')).toBeVisible();
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
}

test('Enter alone books the emergency for the signed-in provider in the first free chair, starting at the floored office time', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY, { linkLastListedProvider: true });
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const firstChair = book.operatories.find((operatory) => operatory.kind === 'chair');
  assert.ok(firstChair);
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  assert.equal(await highlightedRowId(page), opened.providerId);
  assert.notEqual((await rowIds(page))[0], opened.providerId);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.equal(await highlightedRowId(page), firstChair.id);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const [posted] = await settledPostsTo(page, cursor, POSTS, 1);
  assert.ok(posted);
  const sent = body(posted);
  assert.deepEqual(Object.keys(sent).sort(), [
    'appointment_type_id',
    'exam_dentist_id',
    'idempotency_key',
    'minutes',
    'office_id',
    'operatory_id',
    'patient_id',
    'provider_id',
    'starts_local',
  ]);
  assert.equal(sent.starts_local, `${opened.day}T${EARLY_START}:00`);
  assert.equal(sent.minutes, 30);
  assert.equal(sent.appointment_type_id, EMERGENCY_TYPE_ID);
  assert.equal(sent.provider_id, opened.providerId);
  assert.equal(sent.operatory_id, firstChair.id);
  assert.equal(sent.patient_id, await patientIdNamed(page, PATIENT));
  const booked = JSON.parse(posted.responseBody) as { appointment_id: string };
  const card = page.locator(`[data-appointment-id="${booked.appointment_id}"]`);
  await expect(card).toBeVisible();
  assert.match((await card.attribute('aria-label')) ?? '', /^Wren Ashdown, Emergency, 6:30–7:00,/);
  assert.equal(await card.attribute('aria-pressed'), 'true');
  await expect(page.getByTestId('registration-toast')).toHaveText('Booked emergency visit for Wren Ashdown.');
  const landed = (await liveBook(page)).appointments.find((visit) => visit.appointment_id === booked.appointment_id);
  assert.equal(landed?.appointment_type?.name, 'Emergency');
  assert.equal(landed?.starts_local, `${opened.day}T${EARLY_START}:00`);
});

test('the chair step lists the free chairs first, then the busy ones marked busy, and starts on the first free chair', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  assert.ok(chairs.length >= 2);
  const providers = await providersFor(page, opened, await patientIdNamed(page, OTHER_PATIENT));
  const other = providers.providers.find((provider) => provider.id !== opened.providerId);
  assert.ok(other);
  await bookEmergency(page, opened, await patientIdNamed(page, OTHER_PATIENT), {
    time: EARLY_START,
    providerId: other.id,
    chairId: chairs[0].id,
  });
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.equal(await highlightedRowId(page), chairs[1].id);
  assert.deepEqual(await rowIds(page), [...chairs.slice(1), chairs[0]].map((chair) => chair.id));
  assert.deepEqual(await chairLabels(), [...chairs.slice(1).map((chair) => chair.name), `${chairs[0].name} · busy`]);
});

async function chairLabels(): Promise<string[]> {
  const labels: string[] = [];
  for (const id of await rowIds(page)) labels.push((await page.locator(`[data-testid="menu-row-${id}"] .label`).text()).trim());
  return labels;
}

test('a user with no linked provider gets no preselection and the list is whoever can take the visit', async () => {
  const opened = await openAt(page, DEMO_USERS.frontDesk, EARLY);
  assert.equal(opened.providerId, null);
  const providers = await providersFor(page, opened, await patientIdNamed(page, PATIENT));
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  assert.deepEqual(await rowIds(page), providers.providers.map((provider) => provider.id));
  assert.equal(await highlightedRowId(page), providers.providers[0]?.id);
});

test('a doctor already committed in that time is overridden with a reason through the existing step and the visit books', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  await bookEmergency(page, opened, await patientIdNamed(page, OTHER_PATIENT), {
    time: EARLY_START,
    providerId: opened.providerId,
    chairId: chairs[0].id,
  });
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.equal(await highlightedRowId(page), chairs[1].id);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(SENTENCE_CONFLICT);
  await expect(page.getByTestId('menu-row-pick-another')).toHaveCount(1);
  await expect(page.getByTestId('menu-row-override')).toHaveCount(1);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another provider');
  await expect(page.getByTestId('menu-row-override')).toContainText('Override with a reason');
  const [refused] = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(refused?.status, 409);
  const reason = 'Patient is in pain and no other doctor is in';
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
  await page.press('Enter');
  const [first, retry] = await settledPostsTo(page, cursor, POSTS, 2);
  assert.ok(first && retry);
  assert.equal(body(first).double_booking_override, undefined);
  assert.equal(body(retry).double_booking_override, reason);
  assert.notEqual(body(retry).idempotency_key, body(first).idempotency_key);
  assert.equal(body(retry).operatory_id, chairs[1].id);
  const booked = JSON.parse(retry.responseBody) as { appointment_id: string };
  await expect(page.locator(`[data-appointment-id="${booked.appointment_id}"]`)).toBeVisible();
});

const ZONE_SUFFIX = '( Outside preference zone: .+\\.)?';

function bookedToast(name: string): RegExp {
  return new RegExp(`^Booked emergency visit for ${name}\\.${ZONE_SUFFIX}$`);
}

const PINNED = [
  { time: '06:32', start: '06:30', minutes: 30 },
  { time: '10:02', start: '10:00', minutes: 30 },
  { time: '15:32', start: '15:30', minutes: 30 },
  { time: '16:52', start: '16:50', minutes: 30 },
  { time: '23:40', start: '23:40', minutes: 30 },
  { time: '23:57', start: '23:55', minutes: 30 },
];

for (const pinned of PINNED) {
  test(`at ${pinned.time} the emergency starts at ${pinned.start} for ${pinned.minutes} minutes in the first free chair and ends in a booked visit`, async () => {
    const opened = await openAt(page, DEMO_USERS.clinician, pinned.time);
    const book = await dayBookOf(page, opened.officeId, opened.day);
    const held = await heldChairsAcrossMidnight(page, opened, pinned.start, pinned.minutes);
    const firstFree = book.operatories.find((operatory) => operatory.kind === 'chair' && !held.includes(operatory.id));
    assert.ok(firstFree, 'the seed leaves a chair free at this time');
    await page.startKeyboardOnly();
    await openEmergencyFlow(PATIENT);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    assert.equal(await highlightedRowId(page), firstFree.id);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    const last = await finishBooking(page, cursor);
    const sent = body(last);
    assert.equal(sent.starts_local, `${opened.day}T${pinned.start}:00`);
    assert.equal(sent.minutes, pinned.minutes);
    assert.equal(sent.operatory_id, firstFree.id);
    const booked = JSON.parse(last.responseBody) as { appointment_id: string };
    await expect(page.locator(`[data-appointment-id="${booked.appointment_id}"]`)).toBeVisible();
    await expect(page.getByTestId('registration-toast')).toHaveText(bookedToast(PATIENT));
  });
}

test('at 10:02 the doctor is committed, so the flow goes through the override step', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '10:02');
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  assert.equal(providerBusy(book, opened.providerId, '10:00', 30), true);
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const [refused] = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(refused?.status, 409);
  assert.equal((JSON.parse(refused.responseBody) as { override_allowed: boolean }).override_allowed, true);
  await expect(page.getByTestId('menu-row-override')).toHaveCount(1);
  await page.press('Escape');
});

test('at 08:37 no chair is free, so the chair step still asks, lists every chair as busy starting on the first, and posts nothing until one is chosen', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '08:37');
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  assert.deepEqual([...heldChairs(book, '08:35', 30)].sort(), chairs.map((chair) => chair.id).sort());
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.deepEqual(await rowIds(page), chairs.map((chair) => chair.id));
  assert.deepEqual(await chairLabels(), chairs.map((chair) => `${chair.name} · busy`));
  assert.equal(await highlightedRowId(page), chairs[0].id);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && POSTS.test(entry.url));
  assert.deepEqual(posted, []);
});

test('a patient who already has a visit in the span is told so before any step and nothing is posted', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  const providers = await providersFor(page, opened, await patientIdNamed(page, OTHER_PATIENT));
  const other = providers.providers.find((provider) => provider.id !== opened.providerId);
  assert.ok(other);
  await bookEmergency(page, opened, await patientIdNamed(page, OTHER_PATIENT), {
    time: EARLY_START,
    providerId: other.id,
    chairId: chairs[0].id,
  });
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await findPatientByKeys(page, OTHER_PATIENT);
  await page.press('g');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'This patient already has a visit at 6:30 AM today. Open that visit on the schedule, or move it, before booking an emergency.',
  );
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /booking-providers|\/api\/appointments$/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('at 23:57 a patient who has a visit at 12:05 AM tomorrow is told so before any step and nothing is posted', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '23:57');
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chair = book.operatories.find((operatory) => operatory.kind === 'chair');
  assert.ok(chair);
  const marisol = await patientIdNamed(page, OTHER_PATIENT);
  const provider = (await providersFor(page, opened, marisol)).providers[0];
  assert.ok(provider);
  await bookEmergency(page, opened, marisol, {
    day: shiftDate(opened.day, 1),
    time: '00:05',
    providerId: provider.id,
    chairId: chair.id,
  });
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await findPatientByKeys(page, OTHER_PATIENT);
  await page.press('g');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'This patient already has a visit at 12:05 AM tomorrow. Open that visit on the schedule, or move it, before booking an emergency.',
  );
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /booking-providers|\/api\/appointments$/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('at 23:57 the chair step lists a chair booked from 12:00 AM tomorrow as busy after the free ones and books across midnight in a free one', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '23:57');
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  const [taken] = chairs;
  assert.ok(taken);
  const marisol = await patientIdNamed(page, OTHER_PATIENT);
  const provider = (await providersFor(page, opened, marisol)).providers[0];
  assert.ok(provider);
  await bookEmergency(page, opened, marisol, {
    day: shiftDate(opened.day, 1),
    time: '00:00',
    minutes: 60,
    providerId: provider.id,
    chairId: taken.id,
  });
  const held = await heldChairsAcrossMidnight(page, opened, '23:55', 30);
  assert.equal(held.includes(taken.id), true);
  const offered = chairs.filter((chair) => !held.includes(chair.id)).map((chair) => chair.id);
  assert.equal(offered.length > 0, true);
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.deepEqual(await rowIds(page), [...offered, ...chairs.filter((chair) => held.includes(chair.id)).map((chair) => chair.id)]);
  assert.equal(await highlightedRowId(page), offered[0]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const last = await finishBooking(page, cursor);
  const sent = body(last);
  assert.equal(sent.starts_local, `${opened.day}T23:55:00`);
  assert.equal(sent.minutes, 30);
  assert.equal(sent.operatory_id, offered[0]);
});

async function bookOvernightAtFirstChair(opened: Opened): Promise<{ chairId: string; chairs: string[] }> {
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair').map((operatory) => operatory.id);
  const [taken] = chairs;
  assert.ok(taken);
  const marisol = await patientIdNamed(page, OTHER_PATIENT);
  const listed = (await providersFor(page, opened, marisol)).providers;
  const provider = listed.find((candidate) => candidate.id !== opened.providerId);
  assert.ok(provider);
  await bookEmergency(page, opened, marisol, {
    day: shiftDate(opened.day, -1),
    time: '23:40',
    minutes: 60,
    providerId: provider.id,
    chairId: taken,
  });
  return { chairId: taken, chairs };
}

test('at 00:05 a chair held by a visit that began at 11:40 PM yesterday is listed last as busy and nothing is refused', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '00:05');
  const { chairId, chairs } = await bookOvernightAtFirstChair(opened);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.deepEqual(await rowIds(page), [...chairs.filter((id) => id !== chairId), chairId]);
  await page.press('Escape');
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && POSTS.test(entry.url));
  assert.deepEqual(posted, []);
});

test('at 00:05 with yesterday left out of the read, the refused chair is offered no more and the flow ends with the no chair sentence after one post', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, '00:05');
  const { chairId } = await bookOvernightAtFirstChair(opened);
  const today = await dayBookOf(page, opened.officeId, opened.day);
  const yesterday = await dayBookOf(page, opened.officeId, shiftDate(opened.day, -1));
  const session = await pageJson(page, '/api/session');
  const bookUrl = (day: string) => `/api/day-book?office_id=${opened.officeId}&date=${day}`;
  await page.setFetchRules([
    { urlIncludes: '/api/session', method: 'GET', respond: { body: session.body } },
    { urlIncludes: bookUrl(opened.day), method: 'GET', respond: { body: { ...today, operatories: today.operatories.filter((operatory) => operatory.id === chairId) } } },
    { urlIncludes: bookUrl(shiftDate(opened.day, -1)), method: 'GET', respond: { body: { ...yesterday, appointments: [], blockouts: [] } } },
  ]);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.deepEqual(await rowIds(page), [chairId]);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(/ is already booked\.$/);
  assert.deepEqual(await rowIds(page), ['pick-another', 'override']);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another chair');
  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'No chair is free right now. Use Book appointment, then Choose date and time, to book the emergency for a time a chair is free.',
  );
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const posted = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(posted.length, 1);
  assert.equal(posted[0]?.status, 409);
});

test('a chair refused with no override allowed offers only another chair, which goes back to the chair step', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY, { rules: [refuseBookings('operatory', 'Op 1 is already booked.')] });
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Op 1 is already booked.');
  assert.deepEqual(await rowIds(page), ['pick-another']);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another chair');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press('Escape');
  const posted = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(posted.length, 1);
});

test('a provider refused with no override allowed offers only another provider, which goes back to the provider step', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY, { rules: [refuseBookings('dentist', 'Amy is already committed.')] });
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Amy is already committed.');
  assert.deepEqual(await rowIds(page), ['pick-another']);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another provider');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Escape');
  const posted = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(posted.length, 1);
});

const BUSY_CHAIR_REASON = 'Patient has a broken tooth and every other chair is in use';

type Chair = { id: string; name: string };

async function holdFirstChair(opened: Opened, withSignedInProvider: boolean): Promise<Chair[]> {
  assert.ok(opened.providerId);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const chairs = book.operatories.filter((operatory) => operatory.kind === 'chair');
  assert.ok(chairs.length >= 2 && chairs.length <= 9);
  const holder = await patientIdNamed(page, OTHER_PATIENT);
  const other = (await providersFor(page, opened, holder)).providers.find((provider) => provider.id !== opened.providerId);
  assert.ok(other);
  await bookEmergency(page, opened, holder, {
    time: EARLY_START,
    providerId: withSignedInProvider ? opened.providerId : other.id,
    chairId: chairs[0].id,
  });
  return chairs;
}

async function pickBusyChair(chairs: Chair[]): Promise<void> {
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.equal((await rowIds(page))[chairs.length - 1], chairs[0].id);
  await page.press(String(chairs.length));
}

test('a busy chair is refused with its sentence offering Pick another chair and Override, and one typed reason books it beside the holder', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const chairs = await holdFirstChair(opened, false);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pickBusyChair(chairs);
  await expect(page.getByTestId('menu-title')).toHaveText(`${chairs[0].name} is already booked.`);
  assert.deepEqual(await rowIds(page), ['pick-another', 'override']);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another chair');
  await expect(page.getByTestId('menu-row-override')).toContainText('Override with a reason');
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), BUSY_CHAIR_REASON);
  await page.press('Enter');
  const [first, retry] = await settledPostsTo(page, cursor, POSTS, 2);
  assert.ok(first && retry);
  assert.equal(first.status, 409);
  assert.deepEqual(
    [JSON.parse(first.responseBody).role, JSON.parse(first.responseBody).override_allowed],
    ['operatory', true],
  );
  assert.equal(body(first).double_booking_override, undefined);
  assert.equal(retry.status, 200, retry.responseBody);
  assert.equal(body(retry).double_booking_override, BUSY_CHAIR_REASON);
  assert.notEqual(body(retry).idempotency_key, body(first).idempotency_key);
  assert.equal(body(retry).operatory_id, chairs[0].id);
  const booked = JSON.parse(retry.responseBody) as { appointment_id: string };
  await expect(page.locator(`[data-appointment-id="${booked.appointment_id}"]`)).toBeVisible();
  await expect(page.getByTestId('registration-toast')).toHaveText(bookedToast(PATIENT));
  const inChair = (await liveBook(page)).appointments.filter((visit) => visit.operatory_id === chairs[0].id && visit.starts_local.startsWith(`${opened.day}T06:30`));
  assert.equal(inChair.length, 2);
});

test('Pick another chair after a busy chair is refused goes back to the chair step without that chair and the next chair books with no reason', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const chairs = await holdFirstChair(opened, false);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pickBusyChair(chairs);
  await expect(page.getByTestId('menu-title')).toHaveText(`${chairs[0].name} is already booked.`);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.deepEqual(await rowIds(page), chairs.slice(1).map((chair) => chair.id));
  assert.equal(await highlightedRowId(page), chairs[1].id);
  await page.press('Enter');
  const [refused, booked] = await settledPostsTo(page, cursor, POSTS, 2);
  assert.ok(refused && booked);
  assert.equal(refused.status, 409);
  assert.equal(booked.status, 200, booked.responseBody);
  assert.equal(body(booked).operatory_id, chairs[1].id);
  assert.equal(body(booked).double_booking_override, undefined);
});

test('a busy chair and a busy doctor are covered by one typed reason, asked once and posted once', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const chairs = await holdFirstChair(opened, true);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pickBusyChair(chairs);
  await expect(page.getByTestId('menu-title')).toHaveText(`${chairs[0].name} is already booked.`);
  await page.press('o');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), BUSY_CHAIR_REASON);
  await page.press('Enter');
  const posts = await settledPostsTo(page, cursor, POSTS, 2);
  assert.deepEqual(
    posts.map((posted) => posted.status),
    [409, 200],
  );
  assert.equal(JSON.parse(posts[0].responseBody).role, 'operatory');
  assert.equal(body(posts[1]).double_booking_override, BUSY_CHAIR_REASON);
  await expect(page.getByTestId('registration-toast')).toHaveText(bookedToast(PATIENT));
});

test('a doctor already committed with a free chair offers Pick another provider, which goes back to the provider step', async () => {
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const chairs = await holdFirstChair(opened, true);
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  assert.equal(await highlightedRowId(page), chairs[1].id);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(SENTENCE_CONFLICT);
  assert.deepEqual(await rowIds(page), ['pick-another', 'override']);
  await expect(page.getByTestId('menu-row-pick-another')).toContainText('Pick another provider');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Escape');
});

test('a patient refused after the steps ends the flow with the server sentence and no retry row', async () => {
  await openAt(page, DEMO_USERS.clinician, EARLY, { rules: [refuseBookings('patient', 'This patient already has a visit at that time.')] });
  await page.startKeyboardOnly();
  await openEmergencyFlow(PATIENT);
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('This patient already has a visit at that time.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const posted = await settledPostsTo(page, cursor, POSTS, 1);
  assert.equal(posted.length, 1);
});
