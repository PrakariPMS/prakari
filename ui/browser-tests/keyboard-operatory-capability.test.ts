import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  OfficePayload,
  PeopleMatchPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { delay, pageJson, signIn } from './chart.ts';
import { findPatientByKeys } from './emergency.ts';
import { waitDeadline } from './deadline.ts';
import { landedVisit, liveBook, parseOpening, pressSequence, runKeyboardTest, typeIntoFocused } from './keyboard.ts';

const RESTRICTED_TYPE = 'Surgical extraction';
const UNRESTRICTED_TYPE = 'Restorative';
const CAPABLE_CHAIRS = ['Op 2'];
const INCAPABLE_CHAIR = 'Op 1';
const ALL_CHAIRS = ['Op 1', 'Op 2', 'Op 3', 'Op 4'];
const REFUSAL = 'Surgical extraction can only be booked in Op 2.';
const BOOKED_PATIENT = 'Cora Kovacs';
const OVERRIDE_PATIENT = 'Gideon Harrow';
const VISIT_MINUTES = 60;
const SEARCH_DAYS = 8;
const DRAG_PIXELS_PER_MINUTE = 2;

const page = new Browser('prakari-keyboard-operatory-capability', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
}

async function patientId(name: string): Promise<string> {
  const found = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
  assert.equal(found.status, 200, JSON.stringify(found.body));
  const hit = (found.body as PeopleMatchPayload[]).find((entry) => entry.display_name === name);
  assert.ok(hit?.patient_id, `expected ${name} as a patient`);
  return hit.patient_id;
}

async function openingsOn(officeId: string, typeId: string, patient: string, day: string): Promise<BookingOpeningsPayload> {
  const query = new URLSearchParams({
    office_id: officeId,
    appointment_type_id: typeId,
    patient_id: patient,
    minutes: String(VISIT_MINUTES),
    from: day,
    through: day,
    provider: 'first_available',
    exam_dentist: 'none',
  });
  const read = await pageJson(page, `/api/booking-openings?${query.toString()}`);
  assert.equal(read.status, 200, JSON.stringify(read.body));
  return read.body as BookingOpeningsPayload;
}

async function chairLabels(): Promise<string[]> {
  await expect(page.locator('[data-testid^="menu-row-"] .label').first()).toBeVisible();
  return (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim());
}

it(
  'W2-08: Surgical extraction offers only Op 2, books only there, a move into Op 1 is refused with the server sentence, and a double-booking override cannot take Op 1',
  () =>
    runKeyboardTest(
      page,
      'W2-08',
      async () => {
        await signIn(page);
        const book = await liveBook(page);
        const chairIds = new Map(book.operatories.map((operatory) => [operatory.name, operatory.id]));
        const capableIds = CAPABLE_CHAIRS.map((name) => chairIds.get(name));
        const incapableId = chairIds.get(INCAPABLE_CHAIR);
        assert.ok(incapableId && capableIds.every((id) => id !== undefined));
        const officeId = ((await pageJson(page, '/api/offices')).body as OfficePayload[])[0]?.id ?? '';

        const types = (await pageJson(page, `/api/appointment-types?office_id=${officeId}`)).body as BookingAppointmentTypePayload[];
        const restricted = types.find((type) => type.name === RESTRICTED_TYPE);
        const unrestricted = types.find((type) => type.name === UNRESTRICTED_TYPE);
        assert.ok(restricted && unrestricted);
        assert.deepEqual([...restricted.operatory_ids].sort(), [...capableIds].sort());
        assert.deepEqual(unrestricted.operatory_ids, []);

        const bookedPatient = await patientId(BOOKED_PATIENT);
        let sameDay: string | null = null;
        for (let offset = 2; offset < SEARCH_DAYS && sameDay === null; offset += 1) {
          const day = shiftDate(book.date, offset);
          const control = await openingsOn(officeId, unrestricted.id, bookedPatient, day);
          if (control.slots.some((slot) => slot.operatory_id === incapableId)) sameDay = day;
        }
        assert.ok(sameDay, `no day within ${SEARCH_DAYS} days offers ${UNRESTRICTED_TYPE} in ${INCAPABLE_CHAIR}`);
        const offered = await openingsOn(officeId, restricted.id, bookedPatient, sameDay);
        assert.ok(offered.slots.length > 0, `no ${RESTRICTED_TYPE} opening on ${sameDay}`);
        assert.deepEqual(
          [...new Set(offered.slots.map((slot) => slot.operatory_id))].sort(),
          [...capableIds].sort(),
        );

        await page.startKeyboardOnly();
        await findPatientByKeys(page, BOOKED_PATIENT);
        await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
        await page.press('b');
        await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
        await page.press('s');
        await expect(page.getByTestId('menu-title')).toHaveText('Length');
        await page.press('Enter');
        await expect(page.getByTestId('menu-title')).toHaveText('Opening');
        await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
        const rows = (await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents()).map(parseOpening);
        assert.ok(rows.length > 0);
        assert.deepEqual(
          [...new Set(rows.map((row) => row.chair))].filter((name) => !CAPABLE_CHAIRS.includes(name)),
          [],
        );
        const opening = rows[0];

        await page.press('c');
        await typeStep('Date', opening.date);
        await page.press('Enter');
        await typeStep('Time', opening.time);
        await page.press('Enter');
        await expect(page.getByTestId('menu-title')).toHaveText('Chair');
        assert.deepEqual(await chairLabels(), CAPABLE_CHAIRS);
        const bookCursor = await page.fetchCursor();
        await page.press(String(CAPABLE_CHAIRS.indexOf(opening.chair) + 1));
        const booking = await waitForFetch(page, bookCursor, '/api/appointments', 'POST');
        assert.equal(booking.status, 200, booking.responseBody);
        const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
        const visit = await landedVisit(page, booked.appointment_id, opening);

        await pressSequence(page, ['Control+Space', 'a', 'm']);
        await expect(page.getByTestId('menu-title')).toHaveText('Opening');
        await page.press('c');
        await typeStep('Date', opening.date);
        await page.press('Enter');
        await typeStep('Time', opening.time);
        await page.press('Enter');
        await expect(page.getByTestId('menu-title')).toHaveText('Chair');
        const moveChairs = await chairLabels();
        assert.deepEqual(moveChairs, ALL_CHAIRS);
        const moveCursor = await page.fetchCursor();
        await page.press(String(moveChairs.indexOf(INCAPABLE_CHAIR) + 1));
        const refused = await waitForFetch(page, moveCursor, '/reschedule', 'POST');
        assert.equal(refused.status, 409);
        assert.deepEqual(JSON.parse(refused.responseBody), { error: 'operatory_not_capable', message: REFUSAL });
        await expect(page.getByTestId('appointment-toast')).toHaveText(REFUSAL);
        const after = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === booked.appointment_id);
        assert.equal(after?.starts_local, visit.starts_local);
        assert.equal(after?.operatory_id, visit.operatory_id);

        const overridePatient = await patientId(OVERRIDE_PATIENT);
        const overridden = await pageJson(page, '/api/appointments', {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            patient_id: overridePatient,
            office_id: officeId,
            appointment_type_id: restricted.id,
            starts_local: visit.starts_local,
            minutes: VISIT_MINUTES,
            operatory_id: incapableId,
            provider_id: visit.provider_segments[0]?.provider_id,
            exam_dentist_id: null,
            double_booking_override: 'Same dentist, second chair',
          },
        });
        assert.equal(overridden.status, 409, JSON.stringify(overridden.body));
        assert.deepEqual(overridden.body, { error: 'operatory_not_capable', message: REFUSAL });
      },
      (cursor) => [() => undoWrites(page, cursor)],
    ),
);

async function shownDate(): Promise<string> {
  const value = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(value !== null && value !== '', 'expected schedule date');
  return value;
}

async function showDayByKeys(target: string): Promise<void> {
  const deadline = Date.now() + waitDeadline() * 4;
  while (Date.now() < deadline && (await shownDate()) !== target) {
    const before = await shownDate();
    await page.press(before < target ? ']' : '[');
    while (Date.now() < deadline && (await shownDate()) === before) await delay(50);
  }
  assert.equal(await shownDate(), target);
}

it('a drag of a Surgical extraction visit over Op 1 says the server sentence and dropping it there is refused with it', async () => {
  const name = 'a drag of a Surgical extraction visit over Op 1 says the server sentence and dropping it there is refused with it';
  const cursor = await page.fetchCursor();
  try {
    await guard(page, name, async () => {
      await signIn(page);
      const book = await liveBook(page);
      const officeId = ((await pageJson(page, '/api/offices')).body as OfficePayload[])[0]?.id ?? '';
      const types = (await pageJson(page, `/api/appointment-types?office_id=${officeId}`)).body as BookingAppointmentTypePayload[];
      const restricted = types.find((type) => type.name === RESTRICTED_TYPE);
      assert.ok(restricted);
      const patient = await patientId(BOOKED_PATIENT);
      const day = shiftDate(book.date, 2);
      const slot = (await openingsOn(officeId, restricted.id, patient, day)).slots[0];
      assert.ok(slot, `no ${RESTRICTED_TYPE} opening on ${day}`);
      const booked = await pageJson(page, '/api/appointments', {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          patient_id: patient,
          office_id: officeId,
          appointment_type_id: restricted.id,
          starts_local: slot.starts_local,
          minutes: VISIT_MINUTES,
          operatory_id: slot.operatory_id,
          provider_id: slot.provider_id,
          exam_dentist_id: null,
        },
      });
      assert.equal(booked.status, 200, JSON.stringify(booked.body));
      const appointmentId = (booked.body as { appointment_id: string }).appointment_id;
      await showDayByKeys(slot.starts_local.slice(0, 10));
      const card = page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`);
      await expect(card).toBeVisible();
      const from = await card.center();
      await page.mouseMove(from.x, from.y, 2);
      await page.mouseDown();
      await page.mouseMove(from.x + 12, from.y, 3);
      const target = await page.getByTestId('operatory-column').nth(0).boundingBox();
      await page.mouseMove(target.x + target.width / 2, from.y + 10 * DRAG_PIXELS_PER_MINUTE);
      const ghost = page.getByTestId('drag-ghost');
      await expect(ghost).toHaveAttribute('data-verdict', 'conflict');
      await expect(page.getByTestId('drag-reason')).toHaveText(REFUSAL);
      const dropCursor = await page.fetchCursor();
      await page.mouseUp();
      const refused = await waitForFetch(page, dropCursor, '/reschedule', 'POST');
      assert.equal(refused.status, 409);
      assert.deepEqual(JSON.parse(refused.responseBody), { error: 'operatory_not_capable', message: REFUSAL });
      await expect(page.getByTestId('appointment-toast')).toHaveText(REFUSAL);
      await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
      const stored = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === appointmentId);
      assert.equal(stored?.starts_local, slot.starts_local);
      assert.equal(stored?.operatory_id, slot.operatory_id);
    });
  } finally {
    await undoWrites(page, cursor);
  }
});
