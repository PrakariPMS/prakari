import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  ChartSummaryPayload,
  DayBookPayload,
  PeopleMatchPayload,
} from '../src/lib/api/types.ts';
import { formatCents } from '../src/lib/menu/ledger.ts';
import { shiftDate, visitRange } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, pageJson, signInClinician } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import {
  liveBook,
  pressSequence,
  runKeyboardTest,
  selectVisitWithKeys,
  untilRequestsSettle,
  visitAllowing,
} from './keyboard.ts';

const RECALL_PATIENT = 'Odette Brandvold';
const USUAL_HYGIENIST = 'Hannah Brooks, RDH';
const PREFERRED_USUAL = `Preferred: ${USUAL_HYGIENIST}`;
const PROPHY_CODE = 'DEMO-PROPHY';
const PROPHY_FEE_CENTS = 11_500;
const HYGIENE_TYPE_NAME = 'Hygiene / recall';
const HYGIENE_MINUTES = 60;

const page = new Browser('prakari-keyboard-cancel-rebook', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, (cursor) => [() => undoWrites(page, cursor)]));
}

function cardById(appointmentId: string) {
  return page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`);
}

function unscheduledRow(appointmentId: string) {
  return page.locator(`[data-testid="unscheduled-row"][data-appointment="${appointmentId}"]`);
}

function recallRow(name: string) {
  return page.locator(`[data-testid="recall-row"][data-patient="${name}"]`);
}

async function shownDate(): Promise<string> {
  const value = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(value !== null && value !== '', 'expected schedule date');
  return value;
}

async function goToDateByKeys(targetDate: string): Promise<void> {
  const current = await shownDate();
  if (current === targetDate) return;
  const key = current < targetDate ? ']' : '[';
  for (let step = 0; step < 30; step += 1) {
    if ((await shownDate()) === targetDate) return;
    const before = await shownDate();
    await page.press(key);
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      if ((await shownDate()) !== before) break;
      await delay(50);
    }
  }
  assert.equal(await shownDate(), targetDate);
}

async function findOdette(): Promise<{ patientId: string; chartId: string }> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(RECALL_PATIENT)}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const hit = (response.body as PeopleMatchPayload[]).find((entry) => entry.display_name === RECALL_PATIENT);
  assert.ok(hit && hit.patient_id !== null && hit.chart_id !== null, `expected ${RECALL_PATIENT} with chart`);
  return { patientId: hit.patient_id, chartId: hit.chart_id };
}

async function ensureAcceptedProphyItem(chartId: string): Promise<{ planItemId: string; feeCents: number }> {
  const codes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
  assert.equal(codes.status, 200, JSON.stringify(codes.body));
  const prophy = (codes.body as { codes: Array<{ id: string; code: string }> }).codes.find(
    (entry) => entry.code === PROPHY_CODE,
  );
  assert.ok(prophy, `expected ${PROPHY_CODE}`);

  const planned = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'plan_items',
          items: [
            {
              procedure_code_id: prophy.id,
              phase: 1,
              target: {
                numbering_system: null,
                tooth: null,
                surfaces: null,
                region_kind: 'whole_mouth',
                region: null,
              },
              material: null,
              alloy: null,
            },
          ],
        },
      ],
    },
  });
  assert.equal(planned.status, 200, JSON.stringify(planned.body));

  const summary = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(summary.status, 200, JSON.stringify(summary.body));
  const items = (summary.body as ChartSummaryPayload).plan?.items ?? [];
  const item = [...items].reverse().find((entry) => entry.code === PROPHY_CODE && entry.decision === null);
  assert.ok(item, `expected planned ${PROPHY_CODE} item`);
  assert.equal(item.fee_cents, PROPHY_FEE_CENTS);

  const accepted = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'accept_plan_item', plan_item_id: item.plan_item_id }],
    },
  });
  assert.equal(accepted.status, 200, JSON.stringify(accepted.body));
  return { planItemId: item.plan_item_id, feeCents: item.fee_cents };
}

async function bookFutureHygieneVisit(
  officeId: string,
  today: string,
  patientId: string,
  planItemIds?: string[],
): Promise<{ appointmentId: string; date: string; visit: AppointmentPayload }> {
  const typesRes = await pageJson(page, `/api/appointment-types?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(typesRes.status, 200, JSON.stringify(typesRes.body));
  const hygiene = (typesRes.body as BookingAppointmentTypePayload[]).find(
    (entry) => entry.name === HYGIENE_TYPE_NAME,
  );
  assert.ok(hygiene, `expected ${HYGIENE_TYPE_NAME}`);

  const from = shiftDate(today, 2);
  const through = shiftDate(today, 16);
  const query = new URLSearchParams({
    office_id: officeId,
    appointment_type_id: hygiene.id,
    patient_id: patientId,
    minutes: String(HYGIENE_MINUTES),
    from,
    through,
    provider: 'preferred',
    exam_dentist: 'none',
  });
  const openingsRes = await pageJson(page, `/api/booking-openings?${query.toString()}`);
  assert.equal(openingsRes.status, 200, JSON.stringify(openingsRes.body));
  const slot = (openingsRes.body as BookingOpeningsPayload).slots[0];
  assert.ok(slot, 'expected a future hygiene opening at least two days ahead');

  const bookedRes = await pageJson(page, '/api/appointments', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      patient_id: patientId,
      office_id: officeId,
      appointment_type_id: hygiene.id,
      starts_local: slot.starts_local,
      minutes: HYGIENE_MINUTES,
      operatory_id: slot.operatory_id,
      provider_id: slot.provider_id,
      exam_dentist_id: null,
      ...(planItemIds === undefined ? {} : { plan_item_ids: planItemIds }),
    },
  });
  assert.equal(bookedRes.status, 200, JSON.stringify(bookedRes.body));
  const appointmentId = (bookedRes.body as { appointment_id: string }).appointment_id;
  const date = slot.starts_local.slice(0, 10);
  const bookRes = await pageJson(
    page,
    `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${encodeURIComponent(date)}`,
  );
  assert.equal(bookRes.status, 200, JSON.stringify(bookRes.body));
  const visit = (bookRes.body as DayBookPayload).appointments.find(
    (entry) => entry.appointment_id === appointmentId,
  );
  assert.ok(visit, 'expected booked future visit on day book');
  return { appointmentId, date, visit };
}

test('W3-08: cancelling a future hygiene visit by keys with reason schedule conflict offers next hygiene openings for the usual hygienist, returns the patient to recall, lists the reason in Unscheduled, and shows lost production on today rail', async () => {
  await signInClinician(page);
  const todayBook = await liveBook(page);
  const today = todayBook.date;
  const lostBefore = todayBook.cancelled_production_cents;
  const { patientId, chartId } = await findOdette();
  const { planItemId, feeCents } = await ensureAcceptedProphyItem(chartId);
  const booked = await bookFutureHygieneVisit(todayBook.office_id, today, patientId, [planItemId]);
  assert.equal(booked.visit.items.length, 1);
  assert.equal(booked.visit.items[0]?.fee_cents, feeCents);

  await page.startKeyboardOnly();
  await goToDateByKeys(booked.date);
  await expect(cardById(booked.appointmentId)).toBeVisible();
  await selectVisitWithKeys(page, booked.visit);
  await expect(page.getByTestId('panel-name')).toHaveText(RECALL_PATIENT);

  const cancelCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await expect(page.getByTestId('menu-row-schedule_conflict')).toContainText('Schedule conflict');
  await expect(page.getByTestId('menu-row-illness')).toContainText('Illness');
  await expect(page.getByTestId('menu-row-cost')).toContainText('Cost');
  await expect(page.getByTestId('menu-row-other')).toContainText('Other');
  await expect(page.getByTestId('menu-row-none')).toContainText('No reason');

  await page.press('s');
  const expectedRange = visitRange(booked.visit.starts_local, booked.visit.ends_local);
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Cancel ${RECALL_PATIENT} at ${expectedRange} (schedule conflict)?`,
  );
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');

  await page.press('Enter');
  const cancelPost = await waitForFetch(page, cancelCursor, `/api/appointments/${booked.appointmentId}/cancel`, 'POST');
  assert.equal(cancelPost.status, 200);
  assert.deepEqual(JSON.parse(cancelPost.requestBody), { reason: 'schedule_conflict' });

  await expect(cardById(booked.appointmentId)).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText(
    `Cancelled ${expectedRange} visit: ${RECALL_PATIENT} · moved to Unscheduled`,
  );

  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${RECALL_PATIENT}`);
  await expect(page.getByTestId('menu-row-rebook')).toContainText('Offer next openings');
  await expect(page.getByTestId('menu-row-skip')).toContainText('Not now');

  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await expect(page.locator('[data-testid="menu-row-preferred"] .label')).toHaveText(PREFERRED_USUAL);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const firstSlot = page.locator('[data-testid^="menu-row-slot:"]').first();
  await expect(firstSlot).toBeVisible();
  await expect(firstSlot).toContainText(USUAL_HYGIENIST);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText(
    `Cancelled ${expectedRange} visit: ${RECALL_PATIENT} · moved to Unscheduled`,
  );

  const row = unscheduledRow(booked.appointmentId);
  await expect(row).toBeVisible();
  await expect(row).toContainText(RECALL_PATIENT);
  await expect(row).toContainText('Cancelled');
  await expect(row).toContainText('schedule conflict');

  await pressSequence(page, ['Control+Space', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
  await pressSequence(page, ['Control+Space', 'l', 'u']);
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
  const returned = recallRow(RECALL_PATIENT);
  await expect(returned).toBeVisible();
  await expect(returned.getByTestId('recall-next-visit')).toHaveText('No visit booked');
  await expect(returned).toHaveAttribute('data-bookable', 'true');

  await pressSequence(page, ['Control+Space', 'l', 'c']);
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', booked.date);
  await expect(page.getByTestId('cancelled-production')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 't']);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', today);
  const expectedLost = lostBefore + feeCents;
  const lost = page.getByTestId('cancelled-production');
  await expect(lost).toHaveAttribute('data-cents', String(expectedLost));
  await expect(lost).toHaveText(`Lost to cancellations ${formatCents(expectedLost)}`);
});

test('choosing r on Next openings after cancelling immediately rebooks the visit with the usual hygienist and removes it from Unscheduled', async () => {
  await signInClinician(page);
  const todayBook = await liveBook(page);
  const { patientId } = await findOdette();
  const booked = await bookFutureHygieneVisit(todayBook.office_id, todayBook.date, patientId);

  await page.startKeyboardOnly();
  await goToDateByKeys(booked.date);
  await expect(cardById(booked.appointmentId)).toBeVisible();
  await selectVisitWithKeys(page, booked.visit);

  const rebookCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${RECALL_PATIENT} at`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${RECALL_PATIENT}`);
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await expect(page.locator('[data-testid="menu-row-preferred"] .label')).toHaveText(PREFERRED_USUAL);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('Enter');

  const rebookPost = await waitForFetch(page, rebookCursor, `/api/appointments/${booked.appointmentId}/rebook`, 'POST');
  assert.equal(rebookPost.status, 200);
  const replacement = JSON.parse(rebookPost.responseBody) as { appointment_id: string };
  assert.notEqual(replacement.appointment_id, booked.appointmentId);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Rebooked ${RECALL_PATIENT}.`);
  await expect(cardById(replacement.appointment_id)).toBeVisible();
  await expect(page.getByTestId('panel-name')).toHaveText(RECALL_PATIENT);
  await expect(unscheduledRow(booked.appointmentId)).toHaveCount(0);
});

test('Escape at reason or confirm posts nothing, and n or Escape at Next openings keeps the cancellation and its Undo intact', async () => {
  await signInClinician(page);
  const visit = await visitAllowing(page, 'cancel');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);

  const noPostCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('i');
  const range = visitRange(visit.starts_local, visit.ends_local);
  await expect(page.getByTestId('menu-title')).toHaveText(`Cancel ${visit.patient_name} at ${range} (illness)?`);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  const cancelPostsBefore = (await page.fetchLog())
    .slice(noPostCursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes('/cancel'));
  assert.deepEqual(cancelPostsBefore, []);
  await expect(cardById(visit.appointment_id)).toBeVisible();

  const noReasonCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText(`Cancel ${visit.patient_name} at ${range}?`);
  await page.press('Enter');
  const noReasonPost = await waitForFetch(page, noReasonCursor, `/api/appointments/${visit.appointment_id}/cancel`, 'POST');
  assert.equal(noReasonPost.status, 200);
  assert.equal(noReasonPost.requestBody, '');
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${visit.patient_name}`);
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
  await expect(unscheduledRow(visit.appointment_id)).toBeVisible();
  await expect(unscheduledRow(visit.appointment_id)).not.toContainText('schedule conflict');
  await page.pressUndo();
  await expect(cardById(visit.appointment_id)).toBeVisible();
  await untilRequestsSettle(page);

  if ((await cardById(visit.appointment_id).attribute('aria-pressed')) !== 'true') {
    await selectVisitWithKeys(page, visit);
  }
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText(`Cancel ${visit.patient_name} at ${range} (other)?`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${visit.patient_name}`);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
  await expect(unscheduledRow(visit.appointment_id)).toContainText('other');
  await page.pressUndo();
  await expect(cardById(visit.appointment_id)).toBeVisible();
});

test('cancelling a visit with no appointment type skips Next openings and leaves the cancellation and toast intact', async () => {
  await signInClinician(page);
  const book = await liveBook(page);
  const visit = await visitAllowing(page, 'cancel');
  const untypedBook: DayBookPayload = {
    ...book,
    appointments: book.appointments.map((card) =>
      card.appointment_id === visit.appointment_id ? { ...card, appointment_type: null } : card,
    ),
  };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book', respond: { status: 200, body: untypedBook } },
  ]);
  await page.reload();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.setFetchRules([]);

  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const range = visitRange(visit.starts_local, visit.ends_local);
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText(`Cancel ${visit.patient_name} at ${range} (cost)?`);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const post = await waitForFetch(page, cursor, `/api/appointments/${visit.appointment_id}/cancel`, 'POST');
  assert.equal(post.status, 200);
  assert.deepEqual(JSON.parse(post.requestBody), { reason: 'cost' });
  await expect(cardById(visit.appointment_id)).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
  await delay(300);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});
