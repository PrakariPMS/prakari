import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, describe } from 'node:test';
import type {
  AppointmentPayload,
  BookingOpeningsPayload,
  BookingSlotPayload,
  DayBookPayload,
  LedgerPayload,
  PatientClaimsPayload,
  WaitlistBoardPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { dayBookOf, patientIdNamed } from './emergency.ts';
import {
  bindKeyboardTests,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';

const CROWN_TYPE_ID = '01JD0000000000000000000053';
const DENTIST_ID = '01JD0000000000000000000030';

async function findOpening(params: {
  officeId: string;
  patientId: string;
  minutes: number;
  from: string;
  through: string;
  provider?: string;
}): Promise<BookingSlotPayload[]> {
  const provider = params.provider ?? DENTIST_ID;
  const query =
    `office_id=${params.officeId}&appointment_type_id=${CROWN_TYPE_ID}` +
    `&patient_id=${params.patientId}&minutes=${params.minutes}` +
    `&from=${params.from}&through=${params.through}&provider=${provider}&exam_dentist=none`;
  const response = await pageJson(page, `/api/booking-openings?${query}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return (response.body as BookingOpeningsPayload).slots;
}

async function dayOffsetSteps(fromDay: string, targetDay: string): Promise<number> {
  const a = Date.parse(`${fromDay}T00:00:00Z`);
  const b = Date.parse(`${targetDay}T00:00:00Z`);
  return Math.round((b - a) / 86_400_000);
}

const page = new Browser('prakari-keyboard-waitlist-policy', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function resetPolicies(): Promise<void> {
  const token = await page.signInAs(DEMO_USERS.manager);
  const response = await page.request('/api/practice/policies', {
    method: 'POST',
    headers: {
      cookie: `session=${token}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: randomUUID(),
      late_cancel_hours: 24,
      late_cancel_fee_cents: 0,
      late_cancel_fee_code: 'D9986',
      long_visit_threshold_minutes: 120,
      long_visit_deposit_cents: 0,
    }),
  });
  assert.equal(response.status, 200);
}

async function setPoliciesByKeyboard(values: {
  lateHours: string;
  lateFee: string;
  code: string;
  longMinutes: string;
  deposit: string;
}): Promise<void> {
  await pressSequence(page, ['Control+Space', 's', 'p']);
  const input = page.getByTestId('menu-filter');
  const title = page.getByTestId('menu-title');
  await expect(title).toContainText('Late cancellation hours');
  await typeIntoFocused(page, input, values.lateHours);
  await page.press('Enter');
  await expect(title).toContainText('Late cancellation fee');
  await typeIntoFocused(page, input, values.lateFee);
  await page.press('Enter');
  await expect(title).toContainText('Late cancellation code');
  await typeIntoFocused(page, input, values.code);
  await page.press('Enter');
  await expect(title).toContainText('Long appointment threshold');
  await typeIntoFocused(page, input, values.longMinutes);
  await page.press('Enter');
  await expect(title).toContainText('Long appointment deposit');
  await typeIntoFocused(page, input, values.deposit);
  await page.press('Enter');
  await expect(title).toContainText('Forbid deleting finalized perio exams');
  await page.press('a');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const saved = await waitForFetch(page, cursor, '/api/practice/policies', 'POST');
  assert.equal(saved.status, 200, saved.responseBody);
  await untilRequestsSettle(page);
}

async function addWaitlistPatientByKeyboard(params: {
  query: string;
  providerKey: string;
  minutes: string;
  priorityKey: 'n' | 'u';
  notes?: string;
}): Promise<void> {
  await page.press('a');
  const title = page.getByTestId('menu-title');
  const input = page.getByTestId('menu-filter');
  const findChoice = page.getByTestId('menu-row-find');
  if ((await findChoice.count()) > 0) {
    await page.press('f');
  }
  await expect(title).toHaveText('Find patient for waitlist');
  await typeIntoFocused(page, input, params.query);
  await page.press('Enter');
  await expect(title).toHaveText('Select patient');
  await page.press('1');
  await expect(title).toHaveText('Preferred provider');
  await page.press(params.providerKey);
  await expect(title).toContainText('Needed minutes');
  await typeIntoFocused(page, input, params.minutes);
  await page.press('Enter');
  await expect(title).toHaveText('Priority');
  await page.press(params.priorityKey);
  await expect(title).toContainText('Notes');
  if (params.notes !== undefined && params.notes !== '') {
    await typeIntoFocused(page, input, params.notes);
  }
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const posted = await waitForFetch(page, cursor, '/api/waitlist', 'POST');
  assert.equal(posted.status, 200, posted.responseBody);
  await untilRequestsSettle(page);
}

async function serverOfficeNow(): Promise<{ today: string; localNow: string; officeId: string }> {
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const serverNow = (session.body as { server_now: string }).server_now;
  const local = await officeLocal(page, serverNow);
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string }>;
  return {
    today: local.slice(0, 10),
    localNow: local.slice(0, 19),
    officeId: offices[0]?.id ?? '',
  };
}

function localDiffHours(laterLocal: string, earlierLocal: string): number {
  const a = Date.parse(`${laterLocal}Z`);
  const b = Date.parse(`${earlierLocal}Z`);
  return (a - b) / 3_600_000;
}

describe('keyboard-waitlist-policy', () => {
  test('W4-04: cancelling a tomorrow crown seat identifies matching waitlist patients in order, offers to #1, books first acceptor, removes from waitlist, and prevents double-offer', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const { today, officeId } = await serverOfficeNow();
    const tomorrow = shiftDate(today, 1);
    const hostPatientId = await patientIdNamed(page, 'Owen Mbeki');
    const openings = await findOpening({
      officeId,
      patientId: hostPatientId,
      minutes: 60,
      from: tomorrow,
      through: shiftDate(today, 3),
      provider: DENTIST_ID,
    });
    const slot = openings[0];
    assert.ok(slot, 'expected an open 60-minute dentist slot');
    const slotDay = slot.starts_local.slice(0, 10);

    const booked = await pageJson(page, '/api/appointments', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        office_id: officeId,
        patient_id: hostPatientId,
        appointment_type_id: CROWN_TYPE_ID,
        operatory_id: slot.operatory_id,
        provider_id: slot.provider_id,
        starts_local: slot.starts_local,
        minutes: 60,
        exam_dentist_id: null,
      },
    });
    assert.equal(booked.status, 200, JSON.stringify(booked.body));
    const sourceAppointmentId = (booked.body as { appointment_id: string }).appointment_id;
    let bookedFromWaitlistId: string | null = null;
    try {
      await page.startKeyboardOnly();
      await pressSequence(page, ['Control+Space', 'g', 'l']);
      await expect(page.getByTestId('waitlist-card')).toBeVisible();

      await addWaitlistPatientByKeyboard({
        query: 'Wren Ashdown',
        providerKey: '1',
        minutes: '60',
        priorityKey: 'n',
        notes: 'Crown seat',
      });
      await addWaitlistPatientByKeyboard({
        query: 'Soren Vale',
        providerKey: '1',
        minutes: '60',
        priorityKey: 'u',
        notes: 'Broken temp',
      });
      await addWaitlistPatientByKeyboard({
        query: 'Odette Brandvold',
        providerKey: 'a',
        minutes: '60',
        priorityKey: 'n',
      });
      await addWaitlistPatientByKeyboard({
        query: 'Marisol Vega',
        providerKey: '1',
        minutes: '90',
        priorityKey: 'u',
      });

      await page.press('Escape');
      await expect(page.getByTestId('waitlist-card')).toHaveCount(0);

      const steps = await dayOffsetSteps(today, slotDay);
      for (let i = 0; i < steps; i += 1) {
        await page.press(']');
        await untilRequestsSettle(page);
      }
      const sourceDayBook = await dayBookOf(page, officeId, slotDay);
      const sourceVisit = sourceDayBook.appointments.find(
        (visit) => visit.appointment_id === sourceAppointmentId,
      );
      assert.ok(sourceVisit, 'expected booked source visit on day book');
      await selectVisitWithKeys(page, sourceVisit);

      await pressSequence(page, ['Control+Space', 'a', 'x']);
      await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
      await page.press('s');
      await expect(page.getByTestId('menu-row-confirm')).toBeVisible();
      const cancelCursor = await page.fetchCursor();
      await page.press('Enter');
      const cancelled = await waitForFetch(page, cancelCursor, `/api/appointments/${sourceAppointmentId}/cancel`, 'POST');
      assert.equal(cancelled.status, 200, cancelled.responseBody);
      await expect(page.getByTestId('menu-row-skip')).toBeVisible();
      await page.press('n');
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      await expect(page.getByTestId('appointment-toast')).toContainText('3 waitlist matches ready (g l)');

      await pressSequence(page, ['Control+Space', 'g', 'l']);
      await expect(page.getByTestId('waitlist-card')).toBeVisible();
      const offerRows = page.getByTestId('waitlist-offer-row');
      await expect(offerRows).toHaveCount(3);
      assert.deepEqual(
        await offerRows.locator('td[data-field="patient"]').allTextContents(),
        ['Soren Vale', 'Wren Ashdown', 'Odette Brandvold'],
      );
      assert.deepEqual(
        await offerRows.locator('td[data-field="status"]').allTextContents(),
        ['Offered', 'Queued', 'Queued'],
      );

      const declineCursor = await page.fetchCursor();
      await page.press('d');
      const declined = await waitForFetch(page, declineCursor, '/decline', 'POST');
      assert.equal(declined.status, 200, declined.responseBody);
      await untilRequestsSettle(page);
      assert.deepEqual(
        await offerRows.locator('td[data-field="status"]').allTextContents(),
        ['Declined', 'Offered', 'Queued'],
      );

      await page.press('j');
      const acceptCursor = await page.fetchCursor();
      await page.press('y');
      const accepted = await waitForFetch(page, acceptCursor, '/accept', 'POST');
      assert.equal(accepted.status, 200, accepted.responseBody);
      await untilRequestsSettle(page);

      assert.deepEqual(
        await offerRows.locator('td[data-field="status"]').allTextContents(),
        ['Declined', 'Accepted', 'Superseded'],
      );
      const waitingNames = await page.getByTestId('waitlist-entry-row').locator('td[data-field="patient"]').allTextContents();
      assert.equal(waitingNames.includes('Wren Ashdown'), false, `accepted patient must leave waiting list: ${waitingNames}`);

      await page.press('j');
      const doubleCursor = await page.fetchCursor();
      await page.press('y');
      await untilRequestsSettle(page);
      const doublePosts = (await page.fetchLog())
        .slice(doubleCursor)
        .filter((entry) => entry.method === 'POST' && entry.url.includes('/accept'));
      assert.deepEqual(doublePosts, []);

      await page.press('Escape');
      await expect(page.getByTestId('waitlist-card')).toHaveCount(0);
      const slotDayBook = await dayBookOf(page, officeId, slotDay);
      const filled = slotDayBook.appointments.find(
        (visit) => visit.patient_name === 'Wren Ashdown' && visit.starts_local === slot.starts_local,
      );
      assert.ok(filled, 'accepted waitlist patient must appear on day book');
      bookedFromWaitlistId = filled.appointment_id;
    } finally {
      if (bookedFromWaitlistId !== null) {
        const token = await page.signInAs(DEMO_USERS.manager);
        await page.request(`/api/appointments/${bookedFromWaitlistId}/cancel`, {
          method: 'POST',
          headers: {
            cookie: `session=${token}`,
            'content-type': 'application/json',
          },
          body: JSON.stringify({ reason: 'other' }),
        });
      }
      const board = (await pageJson(page, `/api/waitlist?office_id=${officeId}`)).body as WaitlistBoardPayload;
      for (const entry of board.entries ?? []) {
        await pageJson(page, `/api/waitlist/${entry.id}/remove`, {
          method: 'POST',
          body: { idempotency_key: randomUUID() },
        });
      }
    }
  });

  test('W4-05: late cancellation inside 24h posts a $75 patient fee with code and note, never sends it to insurance, and allows manager waiver with a recorded reason', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const { today, localNow, officeId } = await serverOfficeNow();
    let patientId = await patientIdNamed(page, 'Wren Ashdown');
    const candidateSlots = await findOpening({
      officeId,
      patientId,
      minutes: 90,
      from: today,
      through: shiftDate(today, 1),
      provider: 'first_available',
    });
    const openSlot = candidateSlots.find((candidate) => {
      const hours = localDiffHours(candidate.starts_local, localNow);
      return hours > 0.25 && hours < 23.75;
    });
    let existingAppointmentId: string | null = null;
    let visitDay = today;
    if (openSlot !== undefined) {
      visitDay = openSlot.starts_local.slice(0, 10);
    } else {
      const todayBook = await dayBookOf(page, officeId, today);
      const cancelTarget = todayBook.appointments.find(
        (visit) =>
          visit.allowed_actions.includes('cancel') &&
          localDiffHours(visit.starts_local, localNow) > 0.25 &&
          localDiffHours(visit.starts_local, localNow) < 23.75,
      );
      assert.ok(cancelTarget, 'expected a scheduled future visit within 24 hours');
      existingAppointmentId = cancelTarget.appointment_id;
      patientId = cancelTarget.patient_id;
      visitDay = cancelTarget.starts_local.slice(0, 10);
    }
    const ledgerBefore = (await pageJson(page, `/api/patients/${patientId}/ledger`)).body as LedgerPayload;

    try {
      await page.startKeyboardOnly();
      await setPoliciesByKeyboard({
        lateHours: '24',
        lateFee: '75',
        code: 'D9986',
        longMinutes: '120',
        deposit: '0',
      });

      let appointmentId = existingAppointmentId;
      if (appointmentId === null && openSlot !== undefined) {
        const booked = await pageJson(page, '/api/appointments', {
          method: 'POST',
          body: {
            idempotency_key: randomUUID(),
            office_id: officeId,
            patient_id: patientId,
            appointment_type_id: CROWN_TYPE_ID,
            operatory_id: openSlot.operatory_id,
            provider_id: openSlot.provider_id,
            starts_local: openSlot.starts_local,
            minutes: 90,
            exam_dentist_id: null,
          },
        });
        assert.equal(booked.status, 200, JSON.stringify(booked.body));
        appointmentId = (booked.body as { appointment_id: string }).appointment_id;
      }
      assert.ok(appointmentId !== null, 'expected an appointment id to cancel');

      const steps = await dayOffsetSteps(today, visitDay);
      if (steps === 0) {
        await page.press(']');
        await untilRequestsSettle(page);
        await page.press('[');
        await untilRequestsSettle(page);
      } else {
        for (let i = 0; i < steps; i += 1) {
          await page.press(']');
          await untilRequestsSettle(page);
        }
      }
      const targetBook = await dayBookOf(page, officeId, visitDay);
      const targetVisit = targetBook.appointments.find(
        (visit) => visit.appointment_id === appointmentId,
      );
      assert.ok(targetVisit, 'expected target visit on day book');
      await selectVisitWithKeys(page, targetVisit);

      await pressSequence(page, ['Control+Space', 'a', 'x']);
      await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
      await page.press('i');
      await expect(page.getByTestId('menu-row-confirm')).toBeVisible();
      const cancelCursor = await page.fetchCursor();
      await page.press('Enter');
      const cancelled = await waitForFetch(page, cancelCursor, `/api/appointments/${appointmentId}/cancel`, 'POST');
      assert.equal(cancelled.status, 200, cancelled.responseBody);
      await expect(page.getByTestId('menu-row-skip')).toBeVisible();
      await page.press('n');
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      await expect(page.getByTestId('appointment-toast')).toContainText('$75.00 late cancellation fee posted');

      await pressSequence(page, ['Control+Space', 'p', 'l']);
      await expect(page.getByTestId('ledger-card')).toBeVisible();
      const feeRow = page.locator('[data-testid="ledger-row"][data-kind="Late cancellation fee"]').first();
      await expect(feeRow).toBeVisible();
      await expect(feeRow.locator('td[data-field="code"]')).toHaveText('D9986');
      await expect(feeRow.locator('td[data-field="amount"]')).toHaveText('$75.00');
      await expect(feeRow.locator('td[data-field="reason"]')).toContainText('policy 24h');

      const claimsRes = await pageJson(page, `/api/patients/${patientId}/claims`);
      assert.equal(claimsRes.status, 200);
      const claims = claimsRes.body as PatientClaimsPayload;
      assert.equal(
        claims.unclaimed.some((item) => item.code === 'D9986'),
        false,
        'late cancellation fee must never be billable to insurance',
      );

      for (let step = 0; step < 30; step += 1) {
        const highlighted = await feeRow.attribute('data-highlighted');
        if (highlighted === 'true') break;
        await page.press('j');
      }
      await expect(feeRow).toHaveAttribute('data-highlighted', 'true');

      await page.press('w');
      const reasonInput = page.getByTestId('menu-filter');
      await expect(page.getByTestId('menu-title')).toHaveText('Reason for waiving late cancellation fee');
      await typeIntoFocused(page, reasonInput, 'Medical emergency');
      await page.press('Enter');
      await expect(page.getByTestId('menu-row-save')).toBeVisible();
      const waiveCursor = await page.fetchCursor();
      await page.press('Enter');
      const waived = await waitForFetch(page, waiveCursor, '/waive', 'POST');
      assert.equal(waived.status, 200, waived.responseBody);
      await untilRequestsSettle(page);

      const waiverRow = page.locator('[data-testid="ledger-row"][data-kind="Fee waiver"]').first();
      await expect(waiverRow).toBeVisible();
      await expect(waiverRow.locator('td[data-field="reason"]')).toContainText('Medical emergency');

      const ledgerAfter = (await pageJson(page, `/api/patients/${patientId}/ledger`)).body as LedgerPayload;
      assert.equal(ledgerAfter.balance_cents, ledgerBefore.balance_cents);
      await page.press('Escape');
      await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    } finally {
      await resetPolicies();
    }
  });

  test('W4-06: long appointment requires $200 deposit before hold, states policy in confirmation, and applies deposit to patient balance', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const { today, officeId } = await serverOfficeNow();
    const patientId = await patientIdNamed(page, 'Marisol Vega');
    const ledgerBefore = (await pageJson(page, `/api/patients/${patientId}/ledger`)).body as LedgerPayload;
    assert.ok(ledgerBefore.balance_cents >= 20000, 'Marisol Vega should have at least $200 balance to apply deposit');
    const longOpenings = await findOpening({
      officeId,
      patientId,
      minutes: 180,
      from: shiftDate(today, 2),
      through: shiftDate(today, 6),
      provider: DENTIST_ID,
    });
    const slot = longOpenings[0];
    assert.ok(slot, 'expected an open 3-hour dentist slot');
    const visitDay = slot.starts_local.slice(0, 10);
    let appointmentId: string | null = null;

    try {
      await page.startKeyboardOnly();
      await setPoliciesByKeyboard({
        lateHours: '24',
        lateFee: '0',
        code: 'D9986',
        longMinutes: '120',
        deposit: '200',
      });

      await page.reset();
      await openDayBook(page, DEMO_USERS.stockFrontDesk);
      await page.startKeyboardOnly();

      const fdToken = await page.signInAs(DEMO_USERS.stockFrontDesk);
      const bookedRes = await page.request('/api/appointments', {
        method: 'POST',
        headers: {
          cookie: `session=${fdToken}`,
          'content-type': 'application/json',
        },
        body: JSON.stringify({
          idempotency_key: randomUUID(),
          office_id: officeId,
          patient_id: patientId,
          appointment_type_id: CROWN_TYPE_ID,
          operatory_id: slot.operatory_id,
          provider_id: slot.provider_id,
          starts_local: slot.starts_local,
          minutes: 180,
          exam_dentist_id: null,
        }),
      });
      assert.equal(bookedRes.status, 200);
      appointmentId = ((await bookedRes.json()) as { appointment_id: string }).appointment_id;

      const steps = await dayOffsetSteps(today, visitDay);
      for (let i = 0; i < steps; i += 1) {
        await page.press(']');
        await untilRequestsSettle(page);
      }
      const depositDayBook = await dayBookOf(page, officeId, visitDay);
      const depositVisit = depositDayBook.appointments.find(
        (visit) => visit.appointment_id === appointmentId,
      );
      assert.ok(depositVisit, 'expected long appointment on day book');
      await selectVisitWithKeys(page, depositVisit);

      await expect(page.getByTestId('panel-deposit')).toContainText('Deposit required');
      await expect(page.getByTestId('panel-deposit')).toContainText('$200.00');

      const confirmBefore = await pageJson(page, `/api/appointments/${appointmentId}/confirm`, {
        method: 'POST',
      });
      assert.equal(confirmBefore.status, 409);

      await pressSequence(page, ['Control+Space', 'a', 'e']);
      await expect(page.getByTestId('menu-title')).toHaveText('Deposit tender');
      await page.press('c');
      await expect(page.getByTestId('menu-title')).toContainText('Deposit amount');
      await page.press('Enter');
      await expect(page.getByTestId('menu-row-save')).toBeVisible();
      const collectCursor = await page.fetchCursor();
      await page.press('Enter');
      const collected = await waitForFetch(page, collectCursor, `/api/appointments/${appointmentId}/deposit`, 'POST');
      assert.equal(collected.status, 200, collected.responseBody);
      await untilRequestsSettle(page);

      await expect(page.getByTestId('panel-deposit')).toContainText('Deposit held');
      await expect(page.getByTestId('panel-deposit-policy')).toContainText('$200.00 deposit');
      await expect(page.getByTestId('panel-deposit-policy')).toContainText('2 hours');
      await expect(page.getByTestId('panel-deposit-policy')).toContainText('applied to your balance');

      const ledgerBeforeApply = (await pageJson(page, `/api/patients/${patientId}/ledger`)).body as LedgerPayload;
      assert.ok(ledgerBeforeApply.applicable_credit_cents > 0, 'expected applicable deposit credit');
      assert.ok(ledgerBeforeApply.credit_cents >= 20000, 'expected $200 deposit credit on ledger');

      await pressSequence(page, ['Control+Space', 'p', 'l']);
      await expect(page.getByTestId('ledger-card')).toBeVisible();
      await page.press('a');
      await expect(page.getByTestId('menu-row-post')).toBeVisible();
      const applyCursor = await page.fetchCursor();
      await page.press('Enter');
      const applied = await waitForFetch(page, applyCursor, `/api/patients/${patientId}/credit/apply`, 'POST');
      assert.equal(applied.status, 200, applied.responseBody);
      await untilRequestsSettle(page);
      await page.press('Escape');
      await expect(page.getByTestId('ledger-card')).toHaveCount(0);

      const ledgerAfter = (await pageJson(page, `/api/patients/${patientId}/ledger`)).body as LedgerPayload;
      assert.equal(
        ledgerAfter.balance_cents,
        ledgerBeforeApply.balance_cents - ledgerBeforeApply.applicable_credit_cents,
      );
      assert.equal(
        ledgerAfter.credit_cents,
        ledgerBeforeApply.credit_cents - ledgerBeforeApply.applicable_credit_cents,
      );

      const dayAfter: DayBookPayload = await dayBookOf(page, officeId, visitDay);
      const updatedCard: AppointmentPayload | undefined = dayAfter.appointments.find(
        (visit) => visit.appointment_id === appointmentId,
      );
      assert.equal(updatedCard?.deposit?.status, 'applied');
    } finally {
      if (appointmentId !== null) {
        const token = await page.signInAs(DEMO_USERS.manager);
        await page.request(`/api/appointments/${appointmentId}/cancel`, {
          method: 'POST',
          headers: {
            cookie: `session=${token}`,
            'content-type': 'application/json',
          },
          body: JSON.stringify({ reason: 'other' }),
        });
      }
      await resetPolicies();
    }
  });
});
