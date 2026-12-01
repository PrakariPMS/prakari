import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  OfficePayload,
  RegisteredPatientPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';

const page = new Browser('prakari-keyboard-new-patients', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [undoEverything]));
}

const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const REPORT_NAME = 'new_patients';
const NOT_RECORDED = 'Not recorded';
const NOT_RECORDED_KEY = 'none';
const MORNING = 'T15:00:00Z';
const JULY_SUBTITLE = 'Jul 1, 2031 to Jul 31, 2031';
const FIRST_TEST: Days = { june: '2031-06-10', july: '2031-07-15' };
const SECOND_TEST: Days = { june: '2031-06-11', july: '2031-07-16' };

type ShownReport = { rows: Array<{ key: string; cells: string[] }>; totals: string[] };

type Fixture = { sourceId: string; sourceName: string; countedNames: string[]; countedIds: string[]; uncountedIds: string[] };

type Undo = { at: string; run: () => Promise<void> };

const undoLog: Undo[] = [];
let clock = '';

async function call<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, path + ' ' + JSON.stringify(response.body));
  return response.body as T;
}

async function clockAt(instant: string): Promise<void> {
  clock = instant;
  await page.timecop.freeze(instant);
  await page.signInAs(DEMO_USERS.manager);
}

async function officeId(): Promise<string> {
  return (await call<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
}

async function visitType(office: string): Promise<{ id: string; minutes: number }> {
  const types = await call<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const bookable = types.filter((type) => !type.is_emergency && type.default_minutes !== null);
  const found = bookable.sort((left, right) => (left.default_minutes ?? 0) - (right.default_minutes ?? 0))[0];
  assert.ok(found?.default_minutes, 'a bookable non-emergency appointment type');
  return { id: found.id, minutes: found.default_minutes };
}

async function register(first: string, last: string, born: string, sourceId: string | null, note: string | null): Promise<string> {
  const registered = await call<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: await officeId(),
    person: { first_name: first, last_name: last, birth_date: born },
    referral_source_id: sourceId,
    referral_note: note,
  });
  return registered.patient_id;
}

async function book(patientId: string, day: string, latest: boolean): Promise<string> {
  const office = await officeId();
  const type = await visitType(office);
  const query = new URLSearchParams({
    office_id: office,
    appointment_type_id: type.id,
    patient_id: patientId,
    minutes: String(type.minutes),
    from: day,
    through: day,
    provider: 'first_available',
  });
  const openings = await call<BookingOpeningsPayload>('/api/booking-openings?' + query.toString());
  const slot = latest ? openings.slots[openings.slots.length - 1] : openings.slots[0];
  assert.ok(slot, 'an opening on ' + day);
  const booked = await call<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: patientId,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes: type.minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
  rememberUndo(booked.appointment_id, booked.event_id);
  return booked.appointment_id;
}

function rememberUndo(appointmentId: string, eventId: string): void {
  undoLog.push({
    at: clock,
    run: async () => {
      await call('/api/appointments/' + appointmentId + '/undo', { event_id: eventId });
    },
  });
}

async function checkedOut(patientId: string, day: string, latest = false): Promise<void> {
  const appointmentId = await book(patientId, day, latest);
  for (const step of ['arrive', 'seat', 'check-out']) {
    const done = await call<{ event_id: string }>('/api/appointments/' + appointmentId + '/' + step, {});
    rememberUndo(appointmentId, done.event_id);
  }
}

async function addSource(name: string): Promise<string> {
  const created = await call<{ id: string }>('/api/referral-sources', {
    idempotency_key: crypto.randomUUID(),
    name,
    retired: false,
  });
  undoLog.push({
    at: clock,
    run: async () => {
      await call('/api/referral-sources', { idempotency_key: crypto.randomUUID(), id: created.id, name, retired: true });
    },
  });
  return created.id;
}

async function undoEverything(): Promise<void> {
  const pending = undoLog.splice(0).reverse();
  for (const undo of pending) {
    if (undo.at !== clock) await clockAt(undo.at);
    await undo.run();
  }
}

function letters(): string {
  return Array.from({ length: 8 }, () => String.fromCharCode(97 + Math.floor(Math.random() * 26))).join('');
}

type Days = { june: string; july: string };

async function seedPatients(days: Days): Promise<Fixture> {
  const run = letters();
  const sourceName = 'Dr. Patel ' + run;
  const last = 'Referral' + run;
  await clockAt(days.june + MORNING);
  const sourceId = await addSource(sourceName);
  const earlier = await register('Edith', last, '1971-02-03', sourceId, null);
  await checkedOut(earlier, days.june);
  await clockAt(days.july + MORNING);
  const twoVisits = await register('Anna', last, '1972-03-04', sourceId, 'Google');
  await checkedOut(twoVisits, days.july);
  await checkedOut(twoVisits, days.july, true);
  const noted = await register('Bea', last, '1973-04-05', sourceId, 'Mailer');
  await checkedOut(noted, days.july);
  const unasked = await register('Cora', last, '1974-05-06', null, null);
  await checkedOut(unasked, days.july);
  const onlyBooked = await register('Dora', last, '1975-06-07', sourceId, null);
  await book(onlyBooked, days.july, false);
  await checkedOut(earlier, days.july);
  return {
    sourceId,
    sourceName,
    countedNames: ['Anna ' + last, 'Bea ' + last],
    countedIds: [twoVisits, noted],
    uncountedIds: [earlier, unasked, onlyBooked],
  };
}

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function shownReport(): Promise<ShownReport> {
  const rows = await read<ShownReport['rows']>(
    'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => ({ key: row.getAttribute(\'data-key\'), cells: Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent) }))',
  );
  const totals = await page.locator('[data-testid="report-totals"] td').allTextContents();
  return { rows, totals };
}

async function openNewPatientsThisMonth(): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('j');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', REPORT_NAME);
  await pressSequence(page, ['t', 'm']);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toHaveText(JULY_SUBTITLE);
}

async function closeReport(): Promise<void> {
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
}

function figure(shown: ShownReport, key: string): number {
  const row = shown.rows.find((candidate) => candidate.key === key);
  return row === undefined ? 0 : Number(row.cells[1]);
}

function sourceRowsSum(shown: ShownReport): number {
  return shown.rows.reduce((sum, row) => sum + Number(row.cells[1]), 0);
}

async function readNewPatients(): Promise<ShownReport> {
  await openNewPatientsThisMonth();
  const shown = await shownReport();
  await closeReport();
  return shown;
}

async function openJulyBook(days: Days): Promise<void> {
  clock = days.july + MORNING;
  await page.timecop.freeze(clock);
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
}

test('the owner opens New patients by keys and the source counts add up to the total', async () => {
  await openJulyBook(FIRST_TEST);
  const before = await readNewPatients();
  assert.equal(sourceRowsSum(before), Number(before.totals[1]));
  const fixture = await seedPatients(FIRST_TEST);
  const after = await readNewPatients();
  assert.equal(sourceRowsSum(after), Number(after.totals[1]));
  assert.equal(figure(after, fixture.sourceId) - figure(before, fixture.sourceId), 2);
  assert.equal(figure(after, NOT_RECORDED_KEY) - figure(before, NOT_RECORDED_KEY), 1);
  assert.equal(Number(after.totals[1]) - Number(before.totals[1]), 3);
  assert.equal(after.rows.find((row) => row.key === NOT_RECORDED_KEY)?.cells[0], NOT_RECORDED);
  assert.equal(after.rows.find((row) => row.key === fixture.sourceId)?.cells[0], fixture.sourceName);
});

test('Enter on a source row lists the new patients behind it with today as first visit and the note they gave and audits exactly those patients', async () => {
  await openJulyBook(SECOND_TEST);
  const fixture = await seedPatients(SECOND_TEST);
  await openNewPatientsThisMonth();
  const keys = (await shownReport()).rows.map((row) => row.key);
  const target = keys.indexOf(fixture.sourceId);
  assert.ok(target >= 0, 'the new source has a row');
  for (let step = 0; step < target; step += 1) await page.press('j');
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  await expect(page.getByTestId('report-title')).toHaveText('New patients · ' + fixture.sourceName);
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), [
    'Patient',
    'First visit',
    'Also mentioned',
  ]);
  const drilled = await shownReport();
  assert.deepEqual(
    drilled.rows.map((row) => row.cells),
    [
      [fixture.countedNames[0], 'Jul 16, 2031', 'Google'],
      [fixture.countedNames[1], 'Jul 16, 2031', 'Mailer'],
    ],
  );
  await page.signInAs(DEMO_USERS.owner);
  const audited = async (patientId: string) =>
    (await call<ReportPayload>('/api/reports/patient_audit?patient_id=' + patientId)).rows
      .map((row) => [row.cells[2], row.cells[3], row.cells[7], row.cells[8]])
      .filter((cells) => cells[0] === REPORT_NAME);
  for (const patientId of fixture.countedIds) {
    assert.deepEqual(await audited(patientId), [[REPORT_NAME, 'patient', 'success', null]]);
  }
  for (const patientId of fixture.uncountedIds) assert.deepEqual(await audited(patientId), []);
  await page.signInAs(DEMO_USERS.manager);
});

test('a role without report.production is not offered New patients and the office manager is, on key j', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-new_patients')).toContainText('New patients');
  await expect(page.getByTestId('menu-row-new_patients').locator('.key')).toHaveText('j');
  await page.press('Escape');
  await page.endKeyboardOnly();
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-new_patients')).toHaveCount(0);
});
