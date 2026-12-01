import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { longDate, minutesOfDay, shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { signIn } from './chart.ts';
import { bindKeyboardTests, landedVisit, liveBook, parseOpening, pressSequence, selectVisitWithKeys, typeIntoFocused, visitNamed } from './keyboard.ts';
import type { Opening } from './keyboard.ts';

const page = new Browser('prakari-keyboard-typed', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const NEW_VISIT_MINUTES = 60;
const TIME_HINT = 'Type a time like 9, 930, 9:30, 14:00 or 2:30pm.';

async function findPatient(name: string): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

async function openingRows(): Promise<Opening[]> {
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  return (await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents()).map(parseOpening);
}

async function farthestOpening(): Promise<Opening> {
  const rows = await openingRows();
  const firstChair = (await liveBook(page)).operatories[0]?.name;
  const other = rows.filter((opening) => opening.chair !== firstChair).at(-1);
  assert.ok(other, `no opening outside ${firstChair}: ${JSON.stringify(rows)}`);
  return other;
}

function twelveHour(time: string): string {
  const [hours, minutes] = time.split(':').map(Number);
  return `${((hours + 11) % 12) + 1}:${String(minutes).padStart(2, '0')}${hours >= 12 ? 'pm' : 'am'}`;
}

async function chairKey(chair: string): Promise<string> {
  const names = (await liveBook(page)).operatories.map((operatory) => operatory.name);
  const index = names.indexOf(chair);
  assert.ok(index >= 0 && index < 9, `no chair key for ${chair}`);
  return String(index + 1);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
}

async function bookAshdownUpToOpenings(): Promise<void> {
  await findPatient('Ashdown');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('r');
  await expect(page.getByTestId('menu-row-preferred')).toContainText('Hannah Brooks');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
}

async function chooseDateTimeChair(date: string, time: string, chair: string): Promise<void> {
  await page.press('c');
  await typeStep('Date', date);
  await page.press('Enter');
  await typeStep('Time', time);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKey(chair));
}

test('the front desk books an existing patient at a typed date, time and chair and the visit lands there', async () => {
  await signIn(page);
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  await page.startKeyboardOnly();
  await bookAshdownUpToOpenings();
  const opening = await farthestOpening();
  await page.press('c');
  await typeStep('Date', 'tomorrow');
  await expect(page.getByTestId('menu-step-echo')).toHaveText(longDate(shiftDate(shown, 1)));
  await expect(page.getByTestId('menu-echo')).toContainText(`→ ${longDate(shiftDate(shown, 1))}`);
  for (let step = 0; step < 'tomorrow'.length; step += 1) await page.press('Backspace');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), opening.date);
  await expect(page.getByTestId('menu-step-echo')).toHaveText(longDate(opening.date));
  await page.press('Enter');
  await typeStep('Time', '25');
  await expect(page.getByTestId('menu-step-echo')).toHaveText(TIME_HINT);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Time');
  await expect(page.getByTestId('menu-filter')).toHaveValue('25');
  await pressSequence(page, ['Backspace', 'Backspace']);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), twelveHour(opening.time));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  const cursor = await page.fetchCursor();
  await page.press(await chairKey(opening.chair));
  const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
  const sent = JSON.parse(booking.requestBody ?? '{}') as { starts_local: string; minutes: number };
  assert.equal(sent.starts_local, `${opening.date}T${opening.time}:00`);
  await landedVisit(page, booked.appointment_id, opening);
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked Wren Ashdown.');
});

type Visit = AppointmentPayload;
type Book = Awaited<ReturnType<typeof liveBook>>;

function span(book: Book, startsLocal: string, endsLocal: string): [number, number] {
  return [minutesOfDay(book.date, startsLocal), minutesOfDay(book.date, endsLocal)];
}

function overlaps(left: [number, number], right: [number, number]): boolean {
  return left[0] < right[1] && right[0] < left[1];
}

function chairFree(book: Book, chairId: string, window: [number, number], ignore: string): boolean {
  return !book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.appointment_id !== ignore &&
      visit.operatory_id === chairId &&
      overlaps(span(book, visit.starts_local, visit.ends_local), window),
  );
}

function available(book: Book, resourceId: string, window: [number, number]): boolean {
  return book.availability.some((band) => {
    const [from, to] = span(book, band.starts_local, band.ends_local);
    return band.resource.id === resourceId && from <= window[0] && window[1] <= to;
  });
}

function patientFree(book: Book, patientId: string, window: [number, number], ignore: string): boolean {
  return !book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.appointment_id !== ignore &&
      visit.patient_id === patientId &&
      overlaps(span(book, visit.starts_local, visit.ends_local), window),
  );
}

function providerFree(book: Book, providerId: string, window: [number, number], ignore: string): boolean {
  return !book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.appointment_id !== ignore &&
      visit.provider_segments.some(
        (entry) => entry.provider_id === providerId && overlaps(span(book, entry.starts_local, entry.ends_local), window),
      ),
  );
}

type ProviderConflict = { holder: Visit; providerId: string; providerName: string; startsLocal: string; chair: { id: string; name: string } };

function providerConflicts(book: Book): ProviderConflict[] {
  const found: ProviderConflict[] = [];
  for (const holder of book.appointments) {
    if (!holder.allowed_actions.includes('reschedule') || holder.operatory_id === null) continue;
    for (const entry of holder.provider_segments.filter((segment) => segment.role === 'hygienist')) {
      const window = span(book, entry.starts_local, entry.starts_local.slice(0, 11) + hhmm(minutesOfDay(book.date, entry.starts_local) + NEW_VISIT_MINUTES));
      const chair = book.operatories.find((candidate) => chairFree(book, candidate.id, window, '') && available(book, candidate.id, window) && available(book, entry.provider_id, window));
      if (chair) found.push({ holder, providerId: entry.provider_id, providerName: entry.provider_name, startsLocal: entry.starts_local, chair });
    }
  }
  return found;
}

async function providerConflict(): Promise<ProviderConflict> {
  const [conflict] = providerConflicts(await liveBook(page));
  assert.ok(conflict, 'no hygienist visit has a chair free for the whole new visit, so the provider cannot be the only conflict');
  return conflict;
}

function freeSlot(book: Book, conflict: ProviderConflict): { time: string; chair: { id: string; name: string } } | undefined {
  for (let from = 7 * 60; from < 19 * 60; from += 30) {
    const window: [number, number] = [from, from + NEW_VISIT_MINUTES];
    if (!providerFree(book, conflict.providerId, window, '') || !available(book, conflict.providerId, window)) continue;
    const chair = book.operatories.find((candidate) => chairFree(book, candidate.id, window, '') && available(book, candidate.id, window));
    if (chair) return { time: hhmm(from).slice(0, 5), chair };
  }
  return undefined;
}

function hhmm(minutes: number): string {
  return `${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}:00`;
}

async function bookHygieneAt(providerName: string, date: string, time: string, chairName: string): Promise<void> {
  await findPatient('Ashdown');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), providerName);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('c');
  await typeStep('Date', date);
  await page.press('Enter');
  await typeStep('Time', time);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKey(chairName));
}

async function expectOverrideStep(title: string, options: string[]): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  for (const id of ['pick-another', 'override']) {
    await expect(page.getByTestId(`menu-row-${id}`)).toHaveCount(options.includes(id) ? 1 : 0);
  }
}

async function ashdownVisits(): Promise<Visit[]> {
  return (await liveBook(page)).appointments.filter((visit) => visit.patient_name === 'Wren Ashdown');
}

test('a booking refused for the provider offers the step and Escape ends it with nothing booked', async () => {
  await signIn(page);
  const conflict = await providerConflict();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await bookHygieneAt(conflict.providerName, conflict.startsLocal.slice(0, 10), conflict.startsLocal.slice(11, 16), conflict.chair.name);
  await expectOverrideStep(`${conflict.providerName} is already committed.`, ['pick-another', 'override']);
  const refused = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  assert.equal(refused.status, 409);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await ashdownVisits(), []);
});

test('a provider double booking is overridden with a reason and the visit lands in the free chair beside the holder', async () => {
  await signIn(page);
  const conflict = await providerConflict();
  const reason = 'Doctor asked for it';
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await bookHygieneAt(conflict.providerName, conflict.startsLocal.slice(0, 10), conflict.startsLocal.slice(11, 16), conflict.chair.name);
  await expectOverrideStep(`${conflict.providerName} is already committed.`, ['pick-another', 'override']);
  const refused = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const retryCursor = await page.fetchCursor();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
  await page.press('Enter');
  const retry = await waitForFetch(page, retryCursor, '/api/appointments', 'POST');
  const first = JSON.parse(refused.requestBody) as { idempotency_key: string; double_booking_override?: string };
  const sent = JSON.parse(retry.requestBody) as { idempotency_key: string; double_booking_override?: string; operatory_id: string; provider_id: string };
  assert.equal(first.double_booking_override, undefined);
  assert.equal(sent.double_booking_override, reason);
  assert.notEqual(sent.idempotency_key, first.idempotency_key);
  assert.equal(sent.operatory_id, conflict.chair.id);
  assert.equal(sent.provider_id, conflict.providerId);
  const booked = JSON.parse(retry.responseBody) as { appointment_id: string };
  await landedVisit(page, booked.appointment_id, { date: conflict.startsLocal.slice(0, 10), time: conflict.startsLocal.slice(11, 16), chair: conflict.chair.name });
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked Wren Ashdown.');
  const holder = (await liveBook(page)).appointments.find((visit) => visit.appointment_id === conflict.holder.appointment_id);
  assert.equal(holder?.starts_local, conflict.holder.starts_local);
  assert.equal(holder?.ends_local, conflict.holder.ends_local);
  assert.equal(holder?.operatory_id, conflict.holder.operatory_id);
  assert.equal(holder?.status, conflict.holder.status);
});

test('picking another time after a provider refusal returns to the time step and a free time books', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const conflict = providerConflicts(book).find((candidate) => freeSlot(book, candidate) !== undefined);
  assert.ok(conflict, 'no provider with a refused time also has a free hour in some chair');
  const free = freeSlot(book, conflict);
  assert.ok(free);
  const freeTime = free.time;
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await bookHygieneAt(conflict.providerName, conflict.startsLocal.slice(0, 10), conflict.startsLocal.slice(11, 16), conflict.chair.name);
  await expectOverrideStep(`${conflict.providerName} is already committed.`, ['pick-another', 'override']);
  await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const retryCursor = await page.fetchCursor();
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Time');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), freeTime);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKey(free.chair.name));
  const retry = await waitForFetch(page, retryCursor, '/api/appointments', 'POST');
  const sent = JSON.parse(retry.requestBody) as { starts_local: string; double_booking_override?: string };
  assert.equal(sent.starts_local, `${conflict.startsLocal.slice(0, 10)}T${freeTime}:00`);
  assert.equal(sent.double_booking_override, undefined);
  const booked = JSON.parse(retry.responseBody) as { appointment_id: string };
  await landedVisit(page, booked.appointment_id, { date: conflict.startsLocal.slice(0, 10), time: freeTime, chair: free.chair.name });
});

test('a booking refused for the chair offers only picking another time', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const hygienists = new Map(
    book.appointments.flatMap((visit) => visit.provider_segments).filter((entry) => entry.role === 'hygienist').map((entry) => [entry.provider_id, entry.provider_name]),
  );
  let found: { visit: Visit; providerName: string } | undefined;
  for (const visit of book.appointments) {
    if (visit.status === 'cancelled' || visit.operatory_id === null) continue;
    const window: [number, number] = [minutesOfDay(book.date, visit.starts_local), minutesOfDay(book.date, visit.starts_local) + NEW_VISIT_MINUTES];
    const providerId = [...hygienists.keys()].find((id) => providerFree(book, id, window, '') && available(book, id, window));
    if (providerId !== undefined) {
      found = { visit, providerName: hygienists.get(providerId) ?? '' };
      break;
    }
  }
  assert.ok(found, 'no visit time leaves a hygienist free while its chair is taken');
  const chair = book.operatories.find((candidate) => candidate.id === found.visit.operatory_id);
  assert.ok(chair);
  await page.startKeyboardOnly();
  await bookHygieneAt(found.providerName, found.visit.starts_local.slice(0, 10), found.visit.starts_local.slice(11, 16), chair.name);
  await expectOverrideStep(`${chair.name} is already booked.`, ['pick-another']);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await ashdownVisits(), []);
});

test('a blank double booking reason keeps the step open and books nothing', async () => {
  await signIn(page);
  const conflict = await providerConflict();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await bookHygieneAt(conflict.providerName, conflict.startsLocal.slice(0, 10), conflict.startsLocal.slice(11, 16), conflict.chair.name);
  await expectOverrideStep(`${conflict.providerName} is already committed.`, ['pick-another', 'override']);
  await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const retryCursor = await page.fetchCursor();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
  await page.press('Enter');
  await expectOverrideStep('A reason is required', ['pick-another', 'override']);
  const posts = (await page.fetchLog()).slice(retryCursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/api/appointments'));
  assert.equal(posts.length, 0);
  await page.press('Escape');
  assert.deepEqual(await ashdownVisits(), []);
});

test('a reschedule onto a provider already committed is overridden with a reason', async () => {
  await signIn(page);
  const book = await liveBook(page);
  type Move = { mover: Visit; holder: Visit; providerId: string; startsLocal: string; chair: { id: string; name: string }; minutes: number };
  let found: Move | undefined;
  for (const mover of book.appointments) {
    if (!mover.allowed_actions.includes('reschedule') || mover.appointment_type === null) continue;
    const own = mover.provider_segments.find((entry) => entry.role === 'hygienist') ?? mover.provider_segments.find((entry) => entry.role === 'dentist');
    if (!own) continue;
    const [from, to] = span(book, mover.starts_local, mover.ends_local);
    for (const holder of book.appointments) {
      if (holder.appointment_id === mover.appointment_id || holder.status === 'cancelled') continue;
      const held = holder.provider_segments.find((entry) => entry.provider_id === own.provider_id);
      if (!held) continue;
      const window: [number, number] = [minutesOfDay(book.date, held.starts_local), minutesOfDay(book.date, held.starts_local) + (to - from)];
      const chair = book.operatories.find((candidate) => chairFree(book, candidate.id, window, mover.appointment_id));
      if (chair && available(book, chair.id, window) && mover.provider_segments.every((entry) => available(book, entry.provider_id, window)) && patientFree(book, mover.patient_id, window, mover.appointment_id) && mover.provider_segments.every((entry) => entry.provider_id === own.provider_id || providerFree(book, entry.provider_id, window, mover.appointment_id))) {
        found = { mover, holder, providerId: own.provider_id, startsLocal: held.starts_local, chair, minutes: to - from };
        break;
      }
    }
    if (found) break;
  }
  assert.ok(found, 'no visit can move onto another visit of its provider with the chair, patient and exam dentist free');
  const reason = 'Provider agreed to double up';
  const providerName = found.mover.provider_segments.find((entry) => entry.provider_id === found.providerId)?.provider_name ?? '';
  const date = found.startsLocal.slice(0, 10);
  const time = found.startsLocal.slice(11, 16);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, found.mover);
  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const cursor = await page.fetchCursor();
  await page.press('c');
  await typeStep('Date', date);
  await page.press('Enter');
  await typeStep('Time', time);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKey(found.chair.name));
  await expectOverrideStep(`${providerName} is already committed.`, ['pick-another', 'override']);
  const refused = await waitForFetch(page, cursor, '/reschedule', 'POST');
  assert.equal(refused.status, 409);
  const retryCursor = await page.fetchCursor();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
  await page.press('Enter');
  const retry = await waitForFetch(page, retryCursor, '/reschedule', 'POST');
  const sent = JSON.parse(retry.requestBody) as { double_booking_override?: string; idempotency_key: string };
  assert.equal(sent.double_booking_override, reason);
  assert.notEqual(sent.idempotency_key, (JSON.parse(refused.requestBody) as { idempotency_key: string }).idempotency_key);
  await landedVisit(page, found.mover.appointment_id, { date, time, chair: found.chair.name });
  await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${found.mover.patient_name}.`);
  const holder = (await liveBook(page)).appointments.find((visit) => visit.appointment_id === found.holder.appointment_id);
  assert.equal(holder?.starts_local, found.holder.starts_local);
  assert.equal(holder?.operatory_id, found.holder.operatory_id);
});

test('the front desk reschedules a visit to a typed date, time and chair', async () => {
  await signIn(page);
  const visit = await visitNamed(page, 'Owen Mbeki', 'reschedule');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const opening = await farthestOpening();
  await page.press('c');
  await typeStep('Date', opening.date);
  await page.press('Enter');
  await typeStep('Time', twelveHour(opening.time));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  await page.press(await chairKey(opening.chair));
  await landedVisit(page, visit.appointment_id, opening);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${visit.patient_name}.`);
});

test('a dentist exam left on First available books at a typed time with a real exam dentist', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const segments = book.appointments.flatMap((visit) => visit.provider_segments);
  const hygienist = segments.find((segment) => segment.role === 'hygienist');
  const dentist = segments.find((segment) => segment.role === 'dentist');
  assert.ok(hygienist && dentist);
  const stood = { id: 'stand-in-dentist', name: 'Dr. Stand-in' };
  await page.setFetchRules([
    {
      urlIncludes: '/api/booking-providers',
      method: 'GET',
      respond: {
        body: {
          providers: [{ id: hygienist.provider_id, name: hygienist.provider_name }],
          dentists: [stood, { id: dentist.provider_id, name: dentist.provider_name }],
          default_provider_id: hygienist.provider_id,
          default_dentist_id: null,
        },
      },
    },
  ]);
  await page.reload();
  await expect(page.getByTestId('date-label')).toBeVisible();
  await page.startKeyboardOnly();
  await findPatient('Ashdown');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Exam dentist');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const opening = await farthestOpening();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Exam dentist');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), dentist.provider_name);
  await page.press('Enter');
  await typeStep('Date', opening.date);
  await page.press('Enter');
  await typeStep('Time', twelveHour(opening.time));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  const cursor = await page.fetchCursor();
  await page.press(await chairKey(opening.chair));
  const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const sent = JSON.parse(booking.requestBody) as { exam_dentist_id: string | null };
  assert.equal(sent.exam_dentist_id, dentist.provider_id);
  const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
  await landedVisit(page, booked.appointment_id, opening);
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked Wren Ashdown.');
});

test('a typed time with a dentist exam and no dentist to do it says so and asks nothing further', async () => {
  await signIn(page);
  const hygienist = (await liveBook(page)).appointments
    .flatMap((visit) => visit.provider_segments)
    .find((segment) => segment.role === 'hygienist');
  assert.ok(hygienist);
  await page.setFetchRules([
    {
      urlIncludes: '/api/booking-providers',
      method: 'GET',
      respond: {
        body: {
          providers: [{ id: hygienist.provider_id, name: hygienist.provider_name }],
          dentists: [],
          default_provider_id: hygienist.provider_id,
          default_dentist_id: null,
        },
      },
    },
  ]);
  await page.reload();
  await expect(page.getByTestId('date-label')).toBeVisible();
  await page.startKeyboardOnly();
  await findPatient('Ashdown');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  await page.press('c');
  await expect(page.getByTestId('appointment-toast')).toHaveText(
    'No dentist is available for the exam. Book without the exam or pick another type.',
  );
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});
