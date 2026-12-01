import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AppointmentPayload,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  DueRecallPayload,
  InsurancePlanPayload,
  OfficePayload,
  PeopleMatchPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay, openDayBook, pageJson, signIn } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  highlightedOpening,
  landedVisit,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  settledPostsTo,
  typeIntoFocused,
  untilRequestsSettle,
  visitCard,
} from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const SWITCHED_PATIENT = 'Odette Brandvold';
const CHECKED_OUT_PATIENT = 'Perrin Kessler';
const OWN_INTERVAL_PATIENT = 'Tobias Marchetti';
const HYGIENE_TYPE = 'Hygiene / recall';
const VERIFY_CHIP = 'Verify eligibility';
const FROZEN_MORNING = 'T15:00:00Z';
const FROZEN_DAY = '2031-06-10';
const PRACTICE_INTERVAL_MONTHS = 6;
const OWN_INTERVAL_MONTHS = 3;
const OPENING_SPAN_DAYS = 14;
const DAY_MS = 86_400_000;
const COVERAGE_POST = /\/api\/patients\/[^/]+\/coverage$/;
const APPOINTMENT_POST = /\/api\/appointments$/;

const page = new Browser('prakari-keyboard-recall-eligibility', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function addMonths(date: string, months: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const first = new Date(Date.UTC(year, month - 1 + months, 1));
  const lastDay = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
  return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, lastDay)))
    .toISOString()
    .slice(0, 10);
}

function addDays(date: string, days: number): string {
  return new Date(Date.parse(date + 'T00:00:00Z') + days * DAY_MS).toISOString().slice(0, 10);
}

async function api<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, path + ' ' + response.status + ' ' + JSON.stringify(response.body));
  return response.body as T;
}

async function shownDate(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date !== null && date !== '', 'the schedule shows no date');
  return date;
}

async function patientIdNamed(name: string): Promise<string> {
  const people = await api<PeopleMatchPayload[]>('/api/people?q=' + encodeURIComponent(name));
  const found = people.find((person) => person.display_name === name)?.patient_id;
  assert.ok(found, 'no patient named ' + name);
  return found;
}

function recallRow(name: string) {
  return page.locator('[data-testid="recall-row"][data-patient="' + name + '"]');
}

function cardById(appointmentId: string) {
  return page.locator('[data-testid="appointment-card"][data-appointment-id="' + appointmentId + '"]');
}

async function selectPatientByFind(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toContainText(name);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(name);
}

async function openRecallList(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

async function showView(key: 'd' | 'u', view: 'due' | 'unbooked'): Promise<void> {
  await pressSequence(page, ['Control+Space', 'l', key]);
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', view);
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

async function closeRecallList(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'l', 'c']);
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
}

async function highlightRecallPatient(name: string): Promise<void> {
  const rows = await page.getByTestId('recall-row').count();
  for (let step = 0; step <= rows; step += 1) {
    const read = await page.evalScript(
      'document.querySelector(\'[data-testid="recall-row"].hi\')?.dataset.patient ?? null',
    );
    if (read.result === name) return;
    await page.press('j');
    await delay(100);
  }
  throw new Error('j never highlighted ' + name);
}

async function cardPressed(appointmentId: string): Promise<boolean> {
  const read = await page.evalScript(
    'document.querySelector(\'[data-testid="appointment-card"][data-appointment-id="' + appointmentId + '"]\')?.getAttribute(\'aria-pressed\') ?? null',
  );
  return read.result === 'true';
}

async function selectVisit(visit: AppointmentPayload): Promise<void> {
  const visits = (await liveBook(page)).appointments.filter((card) => card.status !== 'cancelled').length;
  for (let step = 0; step <= visits; step += 1) {
    if (await cardPressed(visit.appointment_id)) return;
    await page.press('j');
    await delay(150);
  }
  throw new Error('j never selected ' + visit.patient_name);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function addPrimaryPlanByKeys(planLabel: string, from: string): Promise<void> {
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'i']);
  await typeStep('Insurance plan', planLabel);
  await expect(page.getByTestId('menu-title')).toHaveText('Subscriber');
  await page.press('s');
  await typeStep('Member id (Enter to skip)', '');
  await typeStep('Group number (Enter to skip)', '');
  await typeStep('Effective from', from);
  await expect(page.getByTestId('menu-title')).toHaveText('Order');
  await page.press('p');
  const posts = await settledPostsTo(page, cursor, COVERAGE_POST, 1);
  assert.equal(posts.length, 1);
  assert.equal(posts[0]?.status, 200);
  assert.equal((JSON.parse(posts[0]?.requestBody ?? '{}') as { effective_from: string }).effective_from, from);
}

async function planLabel(carrier: string, plan: string): Promise<string> {
  const catalog = await api<InsurancePlanPayload[]>('/api/insurance-plans');
  const found = catalog.find((entry) => entry.carrier_name === carrier && entry.name === plan);
  assert.ok(found, 'no ' + carrier + ' ' + plan + ' plan in the demo');
  return found.carrier_name + ' · ' + found.name;
}

async function chipCount(): Promise<number> {
  return page.getByTestId('card-verify-coverage').count();
}

async function bookingSearches(cursor: number): Promise<FetchEntry[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const found = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/booking-openings') && entry.method === 'GET' && entry.done);
    if (found.length > 0) return found;
    await delay(50);
  }
  throw new Error('no booking-openings search finished');
}

async function bookedAppointment(cursor: number): Promise<BookedAppointmentPayload> {
  const posts = await settledPostsTo(page, cursor, APPOINTMENT_POST, 1);
  assert.equal(posts.length, 1);
  assert.equal(posts[0]?.status, 200);
  return JSON.parse(posts[0]?.responseBody ?? '{}') as BookedAppointmentPayload;
}

async function bookHygieneVisit(patientId: string, day: string): Promise<AppointmentPayload['appointment_id']> {
  const office = (await api<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
  const types = await api<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const type = types.find((entry) => entry.name === HYGIENE_TYPE);
  assert.ok(type?.default_minutes, 'the hygiene type');
  const search = new URLSearchParams({
    office_id: office,
    appointment_type_id: type.id,
    patient_id: patientId,
    minutes: String(type.default_minutes),
    from: day,
    through: day,
    provider: 'first_available',
  });
  const slot = (await api<BookingOpeningsPayload>('/api/booking-openings?' + search.toString())).slots[0];
  assert.ok(slot, 'an opening on ' + day);
  const booked = await api<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: patientId,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes: type.default_minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
  return booked.appointment_id;
}

async function expectStep(title: string): Promise<void> {
  try {
    await expect(page.getByTestId('menu-title')).toHaveText(title);
  } catch (error) {
    const shown = await page.evalScript("document.querySelector('[data-testid=command-menu]')?.innerText ?? ''");
    throw new Error('expected the ' + title + ' step, the menu shows ' + JSON.stringify(shown.result) + ': ' + String(error).slice(0, 80));
  }
}

async function walkBookingSteps(): Promise<void> {
  await expectStep('Provider');
  await page.press('Enter');
  await expectStep('Dentist exam');
  await page.press('n');
  await expectStep('Length');
  await page.press('Enter');
  await expectStep('Opening');
}

test('W3-09: a patient who switched from Delta to Cigna last month stays on Recall due, is booked by l b, and the card and panel read Verify eligibility while visits of unchanged plans do not', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const today = await shownDate();
  const unchanged = (await liveBook(page)).appointments.filter((card) => card.plan_name !== null);
  assert.ok(unchanged.length > 0, 'cards with a plan on the shown day');
  assert.deepEqual(
    unchanged.filter((card) => card.verify_coverage),
    [],
  );
  assert.equal(await chipCount(), 0);

  const due = (await api<DueRecallPayload[]>('/api/recall/due')).find((entry) => entry.patient_name === SWITCHED_PATIENT);
  assert.ok(due, SWITCHED_PATIENT + ' is due');
  await selectPatientByFind(SWITCHED_PATIENT);
  await addPrimaryPlanByKeys(await planLabel('Delta', 'PPO'), addMonths(today, -12));
  await selectPatientByFind(SWITCHED_PATIENT);
  await addPrimaryPlanByKeys(await planLabel('Cigna', 'PPO'), addMonths(today, -1));

  await openRecallList();
  await expect(recallRow(SWITCHED_PATIENT).getByTestId('recall-due-date')).toHaveText(due.due_date);
  await expect(recallRow(SWITCHED_PATIENT).getByTestId('recall-next-visit')).toHaveText('No visit booked');
  await showView('u', 'unbooked');
  await highlightRecallPatient(SWITCHED_PATIENT);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'l', 'b']);
  await expectStep('Appointment type');
  await page.press('h');
  await expectStep('Provider');
  await page.press('Enter');
  await expectStep('Dentist exam');
  await page.press('n');
  await expectStep('Length');
  await page.press('Enter');
  await expectStep('Plan items for this visit');
  await page.press('n');
  await expectStep('Opening');
  await page.press('Enter');
  const booked = await bookedAppointment(cursor);
  await expect(page.getByTestId('appointment-toast')).toBeVisible();
  await closeRecallList();
  const chip = cardById(booked.appointment_id).getByTestId('card-verify-coverage');
  await expect(chip).toHaveText(VERIFY_CHIP);
  await expect(page.getByTestId('panel-verify-coverage')).toHaveText(VERIFY_CHIP);
  await expect(page.getByTestId('panel-name')).toHaveText(SWITCHED_PATIENT);
  assert.equal(await chipCount(), 1);
  const shown = (await liveBook(page)).appointments;
  assert.deepEqual(
    shown.filter((card) => card.verify_coverage).map((card) => card.appointment_id),
    [booked.appointment_id],
  );
  await untilRequestsSettle(page);
});

test('W2-07: a k after check-out offers openings from six months out for the same visit type, the patient leaves Unbooked, and a new plan by p i flags the new visit', async () => {
  await page.timecop.freeze(FROZEN_DAY + FROZEN_MORNING);
  await openDayBook(page, DEMO_USERS.frontDesk);
  assert.equal(await shownDate(), FROZEN_DAY);
  const patientId = await patientIdNamed(CHECKED_OUT_PATIENT);
  const visitId = await bookHygieneVisit(patientId, FROZEN_DAY);
  await page.reload();
  await page.startKeyboardOnly();
  await expect(page.getByTestId('appointment-card').first()).toBeVisible();
  const original = (await liveBook(page)).appointments.find((card) => card.appointment_id === visitId);
  assert.ok(original?.appointment_type);
  assert.equal(original.appointment_type.name, HYGIENE_TYPE);
  await selectVisit(original);
  for (const [key, chipText] of [['r', 'Waiting'], ['s', 'In chair'], ['o', 'Checked out']] as const) {
    await pressSequence(page, ['Control+Space', 'a', key]);
    await expect(cardById(visitId)).toContainText(chipText);
  }

  await openRecallList();
  await showView('u', 'unbooked');
  await expect(recallRow(CHECKED_OUT_PATIENT)).toHaveCount(1);
  await closeRecallList();
  await selectVisit(original);

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'k']);
  await walkBookingSteps();
  const searches = await bookingSearches(cursor);
  const sent = new URLSearchParams((searches[0]?.url ?? '').split('?')[1]);
  assert.equal(sent.get('from'), 'recall');
  assert.equal(sent.has('through'), false);
  assert.equal(sent.get('appointment_type_id'), original.appointment_type.id);
  const window = await api<BookingOpeningsPayload>(searches[0]?.url ?? '');
  const nextRecall = addMonths(FROZEN_DAY, PRACTICE_INTERVAL_MONTHS);
  assert.equal(window.from, nextRecall);
  assert.equal(window.through, addDays(nextRecall, OPENING_SPAN_DAYS));
  const opening = await highlightedOpening(page);
  assert.equal(opening.date, window.slots[0]?.starts_local.slice(0, 10));
  assert.ok(opening.date >= nextRecall && opening.date <= addDays(nextRecall, OPENING_SPAN_DAYS), opening.date);
  await page.press('Enter');
  const booked = await bookedAppointment(cursor);
  const next = await landedVisit(page, booked.appointment_id, opening);
  assert.equal(next.appointment_type?.id, original.appointment_type.id);
  assert.equal(next.patient_id, patientId);
  assert.equal(await shownDate(), opening.date);
  assert.equal(await chipCount(), 0);

  await openRecallList();
  await showView('u', 'unbooked');
  await expect(recallRow(CHECKED_OUT_PATIENT)).toHaveCount(0);
  await showView('d', 'due');
  await expect(recallRow(CHECKED_OUT_PATIENT).getByTestId('recall-next-visit')).toHaveText(
    'Booked ' + opening.date + ' ' + opening.time,
  );
  await closeRecallList();

  await selectPatientByFind(CHECKED_OUT_PATIENT);
  await addPrimaryPlanByKeys(await planLabel('Delta', 'PPO'), addMonths(FROZEN_DAY, -12));
  await reloadShownDay();
  await expect(cardById(booked.appointment_id)).toBeVisible();
  assert.equal(await chipCount(), 0);
  await selectPatientByFind(CHECKED_OUT_PATIENT);
  await addPrimaryPlanByKeys(await planLabel('Cigna', 'PPO'), FROZEN_DAY);
  await reloadShownDay();
  await expect(cardById(booked.appointment_id).getByTestId('card-verify-coverage')).toHaveText(VERIFY_CHIP);
  assert.equal(await chipCount(), 1);
  await untilRequestsSettle(page);
});

async function untilShownDate(day: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await shownDate()) === day) return;
    await delay(50);
  }
  assert.equal(await shownDate(), day);
}

async function reloadShownDay(): Promise<void> {
  const day = await shownDate();
  await page.press('[');
  await untilShownDate(addDays(day, -1));
  await page.press(']');
  await untilShownDate(day);
  await untilRequestsSettle(page);
}

async function visitOf(name: string): Promise<AppointmentPayload> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const found = (await liveBook(page)).appointments.find((card) => card.patient_name === name);
    if (found) return found;
    await delay(100);
  }
  throw new Error('no visit for ' + name);
}

test('W2-07: a k counts from the patient own recall interval when one is set, and Escape books nothing', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const today = await shownDate();
  const patientId = await patientIdNamed(OWN_INTERVAL_PATIENT);
  const before = (await api<RegistrationPayload>('/api/patients/' + patientId + '/registration')).recall_plan;
  try {
    await selectPatientByFind(OWN_INTERVAL_PATIENT);
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
    await page.press(String(OWN_INTERVAL_MONTHS));
    await expect(page.getByTestId('menu-title')).toHaveText('Recall start date');
    await page.press('k');
    await confirmWithY(
      page,
      'Set recall plan',
      'Set recall plan for ' + OWN_INTERVAL_PATIENT + ': Prophy · ' + OWN_INTERVAL_MONTHS + ' months · keeping last visit date?',
    );
    await expect(page.getByTestId('registration-toast')).toHaveText('Updated recall plan for ' + OWN_INTERVAL_PATIENT + '.');
    await page.press(']');
    await untilShownDate(addDays(today, 1));
    const visit = await visitOf(OWN_INTERVAL_PATIENT);
    await selectVisit(visit);
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'a', 'k']);
    await walkBookingSteps();
    const window = await api<BookingOpeningsPayload>((await bookingSearches(cursor))[0]?.url ?? '');
    assert.equal(window.from, addMonths(today, OWN_INTERVAL_MONTHS));
    assert.notEqual(window.from, addMonths(today, PRACTICE_INTERVAL_MONTHS));
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal((await settledPostsTo(page, cursor, APPOINTMENT_POST, 1)).length, 0);
    await expect(visitCard(page, visit)).toBeVisible();
  } finally {
    await api('/api/patients/' + patientId + '/recall-plan', {
      idempotency_key: crypto.randomUUID(),
      interval_months: before.interval_months,
      kind: before.kind,
      restart: false,
    });
  }
});
