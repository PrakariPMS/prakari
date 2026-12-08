import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { AppointmentPayload, ChartSummaryPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { itemState } from '../src/lib/chart/planCard.ts';
import { OPENING_SPAN_DAYS } from '../src/lib/menu/booking.ts';
import { productionProgress } from '../src/lib/production.ts';
import { shiftDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, delay, openChartAsClinician, pageJson, signIn, signInClinician } from './chart.ts';
import {
  bindKeyboardTests,
  highlightedOpening,
  landedVisit,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  type Opening,
} from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-daybook-production', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const ITEM_FEE = 105000;
const CROWN_FEE = 145000;
const GOAL_TEXT = '$9500.00';
const GOAL_CENTS = '950000';
const ADD_ON_PATIENT = 'Yuki Fernsby';
const ADD_ON_HYGIENIST = 'Luis Ortega, RDH';
const ADD_ON_DENTIST = 'Dr. Naomi Abernathy';
const ADD_ON_HYGIENE_CHAIR = 'Op 4';
const ADD_ON_CROWN_CHAIR = 'Op 2';
const ADD_ON_TIME = '14:30';
const ADD_ON_OVERRIDE_REASON = 'Same-day crown prep';

function money(cents: number): string {
  const dollars = Math.floor(cents / 100);
  const rest = String(cents % 100).padStart(2, '0');
  return `$${dollars}.${rest}`;
}

function productionLine(cents: number): string {
  return `Scheduled production ${productionProgress(cents, Number(GOAL_CENTS)).percent}%`;
}

function productionTip(cents: number): string {
  return `${money(cents)} of ${GOAL_TEXT}`;
}

async function shownDate(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date);
  return date;
}

async function assertRail(scheduled: number): Promise<void> {
  const date = await shownDate();
  const deadline = Date.now() + waitDeadline();
  let book = await liveBook(page);
  while (
    Date.now() < deadline &&
    (book.date !== date || book.production?.scheduled_cents !== scheduled || book.production?.goal_cents !== 950000)
  ) {
    await delay(50);
    book = await liveBook(page);
  }
  assert.equal(book.date, date);
  assert.equal(book.production?.scheduled_cents, scheduled);
  assert.equal(book.production?.goal_cents, 950000);
  const row = page.getByTestId('scheduled-production');
  const progress = productionProgress(scheduled, 950000);
  await expect(row).toHaveAttribute('data-scheduled', String(scheduled));
  await expect(row).toHaveAttribute('data-goal', GOAL_CENTS);
  await expect(row).toHaveAttribute('data-percent', String(progress.percent));
  await expect(row).toHaveAttribute('title', productionTip(scheduled));
  await expect(row).toHaveText(productionLine(scheduled));
  await expect(row.getByRole('progressbar', { name: 'Scheduled production' })).toHaveAttribute(
    'aria-valuenow',
    String(progress.percent),
  );
}

async function productionOn(officeId: string, date: string): Promise<number> {
  if ((await shownDate()) === date) {
    const raw = await page.getByTestId('scheduled-production').attribute('data-scheduled');
    assert.match(raw ?? '', /^\d+$/);
    const scheduled = Number(raw);
    await assertRail(scheduled);
    return scheduled;
  }
  const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${date}`);
  assert.equal(response.status, 200);
  const body = response.body as DayBookPayload;
  assert.equal(body.date, date);
  assert.ok(body.production);
  assert.equal(body.production.goal_cents, 950000);
  return body.production.scheduled_cents;
}

async function goTo(date: string): Promise<void> {
  const label = page.getByTestId('date-label');
  let current = await shownDate();
  for (let step = 0; current !== date; step += 1) {
    assert.ok(step < 40, `stuck at ${current} going to ${date}`);
    const forward = current < date;
    await page.press(forward ? ']' : '[');
    current = shiftDate(current, forward ? 1 : -1);
    await expect(label).toHaveAttribute('data-date', current);
  }
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline && (await liveBook(page)).date !== date) {
    await delay(50);
  }
  assert.equal((await liveBook(page)).date, date);
}

async function findPatient(name: string): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

async function approveAcceptedPlan(search: string, displayPrefix: string, number: string): Promise<void> {
  const chartId = await chartIdOf(page);
  assert.notEqual(chartId, '');
  const summary = await pageJson(page, `/api/charts/${chartId}/summary`);
  assert.equal(summary.ok, true);
  const ids = ((summary.body as ChartSummaryPayload).plan?.items ?? [])
    .filter((item) => itemState(item) === 'accepted')
    .map((item) => item.plan_item_id);
  if (ids.length === 0) return;
  const people = (await pageJson(page, `/api/people?q=${encodeURIComponent(search)}`)).body as Array<{
    display_name: string;
    patient_id: string | null;
  }>;
  const patientId = people.find((person) => person.display_name.startsWith(displayPrefix))?.patient_id;
  assert.ok(patientId);
  const claims = (await pageJson(page, `/api/patients/${patientId}/claims`)).body as {
    coverages: Array<{ coverage_id: string }>;
  };
  if (claims.coverages.length === 0) return;
  const approved = await pageJson(page, `/api/patients/${patientId}/predeterminations`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: claims.coverages[0].coverage_id,
      plan_item_ids: ids,
      number,
      approved_cents: 134400,
      expires_on: '2099-12-31',
    },
  });
  assert.equal(approved.ok, true, JSON.stringify(approved.body));
}

async function acceptVegasPlan(): Promise<void> {
  await findPatient('Vega');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await page.press('c');
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Accepted 4 items for Marisol Vega');
  await approveAcceptedPlan('Vega', 'Marisol', 'PD-PROD-VEGA');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('date-label')).toBeVisible();
}

async function highlightedOnOrAfter(earliest: string): Promise<Opening> {
  const deadline = Date.now() + 15_000;
  let seen = '';
  while (Date.now() < deadline) {
    const read = await page.evalScript(`document.querySelector('[data-testid^="menu-row-slot:"].hi')?.textContent ?? ''`);
    const text = typeof read.result === 'string' ? read.result.trim() : '';
    const match = /^(\d{4}-\d{2}-\d{2}) /.exec(text);
    seen = match?.[1] ?? '';
    if (seen >= earliest) {
      const opening = await highlightedOpening(page);
      assert.ok(opening.date >= earliest);
      return opening;
    }
    await delay(100);
  }
  throw new Error(`later opening stayed at ${seen || 'none'}, wanted ${earliest} or after`);
}

test('the rail shows scheduled production against the goal and it rises by the item fee on booking, moves with a reschedule to another day, and falls on cancel', async () => {
  await signInClinician(page);
  await page.startKeyboardOnly();
  const officeId = (await liveBook(page)).office_id;
  await productionOn(officeId, await shownDate());

  await acceptVegasPlan();
  await findPatient('Vega');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const opening = await highlightedOpening(page);
  const sourceBefore = await productionOn(officeId, opening.date);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
  const visit = await landedVisit(page, booked.appointment_id, opening);
  assert.equal(visit.items.length, 1);
  assert.equal(visit.items[0].code, 'DEMO-RET');
  assert.equal(visit.items[0].fee_cents, ITEM_FEE);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', opening.date);
  const sourceAfter = sourceBefore + ITEM_FEE;
  await assertRail(sourceAfter);
  await expect(cardById(visit.appointment_id)).toHaveAttribute('aria-pressed', 'true');

  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('l');
  const destination = await highlightedOnOrAfter(shiftDate(opening.date, OPENING_SPAN_DAYS + 1));
  assert.notEqual(destination.date, opening.date);
  const destinationBefore = await productionOn(officeId, destination.date);
  await page.press('Enter');
  const moved = await landedVisit(page, booked.appointment_id, destination);
  assert.equal(moved.items.length, 1);
  assert.equal(moved.items[0].fee_cents, ITEM_FEE);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', destination.date);
  await assertRail(destinationBefore + ITEM_FEE);

  await goTo(opening.date);
  await assertRail(sourceBefore);

  await goTo(destination.date);
  const held = (await liveBook(page)).appointments.filter((entry) => entry.patient_name === 'Marisol Vega');
  assert.equal(held.length, 1);
  const cancelled = held[0];
  assert.ok(cancelled);
  assert.equal(cancelled.appointment_id, booked.appointment_id);
  assert.ok(cancelled.allowed_actions.includes('cancel'));
  await selectVisitWithKeys(page, cancelled);
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toContainText('Cancel Marisol Vega at');
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Enter');
  await expect(cardById(cancelled.appointment_id)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText('Next openings for Marisol Vega');
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', destination.date);
  await assertRail(destinationBefore);
});

test('an office with no goal shows no scheduled production row', async () => {
  await signInClinician(page);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('scheduled-production')).toBeVisible();
  await expect(page.getByTestId('open-chair-time')).toBeVisible();
  const book = await liveBook(page);
  assert.ok(book.production);
  assert.equal(book.production.goal_cents, 950000);
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: '/api/day-book',
      respond: { body: { ...book, production: null, cancelled_production_cents: 4242 } },
    },
  ]);
  try {
    const current = await shownDate();
    await page.press(']');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', shiftDate(current, 1));
    await expect(page.getByTestId('scheduled-production')).toHaveCount(0);
    const lost = page.getByTestId('cancelled-production');
    await expect(lost).toHaveAttribute('data-cents', '4242');
    await expect(lost).toHaveText('Lost to cancellations $42.42');
    await expect(page.getByTestId('open-chair-time')).toBeVisible();
  } finally {
    await page.setFetchRules([]);
  }
});

test("cancelling a visit booked for a later day shows its fee as lost to cancellations on today's rail, not on the visit's day, and undo removes it", async () => {
  await signInClinician(page);
  await page.startKeyboardOnly();
  const todayBook = await liveBook(page);
  const today = todayBook.date;
  const before = todayBook.cancelled_production_cents;
  assert.equal(await shownDate(), today);

  await findPatient('Vega');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const opening = await highlightedOpening(page);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
  const visit = await landedVisit(page, booked.appointment_id, opening);
  assert.equal(visit.items.length, 1);
  assert.equal(visit.items[0].code, 'DEMO-RET');
  assert.equal(visit.items[0].fee_cents, ITEM_FEE);

  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('l');
  const destination = await highlightedOnOrAfter(shiftDate(opening.date, OPENING_SPAN_DAYS + 1));
  assert.notEqual(destination.date, today);
  await page.press('Enter');
  const moved = await landedVisit(page, booked.appointment_id, destination);
  assert.equal(moved.items.length, 1);
  assert.equal(moved.items[0].fee_cents, ITEM_FEE);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', destination.date);
  const held = (await liveBook(page)).appointments.filter((entry) => entry.patient_name === 'Marisol Vega');
  assert.equal(held.length, 1);
  const cancelling = held[0];
  assert.ok(cancelling);
  assert.equal(cancelling.appointment_id, booked.appointment_id);
  assert.ok(cancelling.allowed_actions.includes('cancel'));
  if ((await cardById(cancelling.appointment_id).attribute('aria-pressed')) !== 'true') {
    await selectVisitWithKeys(page, cancelling);
  }
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText('Cancel Marisol Vega at');
  await expect(page.getByTestId('menu-title')).toContainText('(schedule conflict)?');
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Enter');
  await expect(cardById(moved.appointment_id)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText('Next openings for Marisol Vega');
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', destination.date);
  await expect(page.getByTestId('cancelled-production')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 't']);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', today);
  const expected = before + ITEM_FEE;
  const lost = page.getByTestId('cancelled-production');
  await expect(lost).toHaveAttribute('data-cents', String(expected));
  await expect(lost).toHaveText(`Lost to cancellations ${money(expected)}`);

  await page.pressUndo();
  if (before === 0) {
    await expect(lost).toHaveCount(0);
  } else {
    await expect(lost).toHaveAttribute('data-cents', String(before));
    await expect(lost).toHaveText(`Lost to cancellations ${money(before)}`);
  }
});

function cardById(appointmentId: string) {
  return page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`);
}

async function waitForVisitFlow(appointmentId: string, expectedFlow: AppointmentPayload['flow']): Promise<AppointmentPayload> {
  const deadline = Date.now() + waitDeadline();
  let last: AppointmentPayload | undefined;
  while (Date.now() < deadline) {
    last = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === appointmentId);
    if (last && last.flow === expectedFlow) return last;
    await delay(50);
  }
  throw new Error(`visit ${appointmentId} flow stayed ${last?.flow ?? 'missing'}, wanted ${expectedFlow}`);
}

async function columnNameOf(appointmentId: string): Promise<string> {
  const result = await page.evalScript(`(() => {
    const columns = [...document.querySelectorAll('[data-testid="operatory-column"]')];
    const index = columns.findIndex((column) => column.querySelector('[data-appointment-id=${JSON.stringify(appointmentId)}]') !== null);
    if (index < 0) return '';
    const headers = [...document.querySelectorAll('[data-testid="operatory-header"] .title')];
    return headers[index]?.textContent?.trim() ?? '';
  })()`);
  return typeof result.result === 'string' ? result.result : '';
}

async function panelProvider(): Promise<string> {
  const result = await page.evalScript(`(() => {
    const terms = [...document.querySelectorAll('[data-testid="side-panel"] dt')];
    const providerTerm = terms.find((term) => term.textContent?.trim() === 'Provider');
    return providerTerm?.nextElementSibling?.textContent?.trim() ?? '';
  })()`);
  return typeof result.result === 'string' ? result.result : '';
}

async function chairKey(chair: string): Promise<string> {
  const names = (await liveBook(page)).operatories.map((operatory) => operatory.name);
  const index = names.indexOf(chair);
  assert.ok(index >= 0 && index < 9, `no chair key for ${chair}`);
  return String(index + 1);
}

async function planAndAcceptCrown(patientName: string): Promise<void> {
  await openChartAsClinician(page, patientName);
  await page.startKeyboardOnly();
  await page.press('Space');
  const quickLine = page.getByTestId('quick-line');
  await expect(quickLine).toBeFocused();
  await typeIntoFocused(page, quickLine, '14 demo-crn');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan Crown #14');
  await page.press('Enter');
  await expect(page.getByTestId('plan-item')).toHaveCount(1);
  await expect(quickLine).toHaveValue('');
  await typeIntoFocused(page, quickLine, '32 x');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan extraction #32');
  await page.press('Enter');
  await expect(page.getByTestId('plan-item')).toHaveCount(2);
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText(`Accepted 2 items for ${patientName}`);
  await approveAcceptedPlan(patientName, patientName, 'PD-PROD-CROWN');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.endKeyboardOnly();
}

test('while a patient is seated for hygiene the coordinator books a second visit the same day with the dentist and the attached crown, each visit keeps its own provider and chair, and scheduled production rises by the item fee', async () => {
  await planAndAcceptCrown(ADD_ON_PATIENT);
  await signIn(page);
  await page.startKeyboardOnly();
  const writeCursor = await page.fetchCursor();

  try {
    const startBook = await liveBook(page);
    const officeId = startBook.office_id;
    const today = await shownDate();
    assert.equal(startBook.date, today);

    const initialVisits = startBook.appointments.filter((entry) => entry.patient_name === ADD_ON_PATIENT);
    assert.equal(initialVisits.length, 1);
    const hygiene = initialVisits[0];
    assert.ok(hygiene);
    assert.equal(hygiene.appointment_type?.name, 'Hygiene / recall');
    assert.equal(
      startBook.operatories.find((operatory) => operatory.id === hygiene.operatory_id)?.name,
      ADD_ON_HYGIENE_CHAIR,
    );
    assert.equal(
      hygiene.provider_segments.find((segment) => segment.role === 'hygienist')?.provider_name,
      ADD_ON_HYGIENIST,
    );
    assert.ok(hygiene.allowed_actions.includes('arrive'));

    await selectVisitWithKeys(page, hygiene);
    await pressSequence(page, ['Control+Space', 'a', 'r']);
    const arrived = await waitForVisitFlow(hygiene.appointment_id, 'arrived');
    assert.ok(arrived.allowed_actions.includes('seat'));

    await pressSequence(page, ['Control+Space', 'a', 's']);
    await waitForVisitFlow(hygiene.appointment_id, 'seated');
    const hygieneCard = cardById(hygiene.appointment_id);
    await expect(hygieneCard.locator('.chip')).toHaveText('In chair');

    const before = await productionOn(officeId, today);

    await pressSequence(page, ['Control+Space', 'p', 'b']);
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
    assert.deepEqual(
      (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim()),
      ['#14 · DEMO-CRN Crown', '#32 · DEMO-EXT Extraction', 'All', 'None'],
    );
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Date');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), today);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Time');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), ADD_ON_TIME);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    await page.press(await chairKey(ADD_ON_CROWN_CHAIR));
    await expect(page.getByTestId('menu-title')).toHaveText(`${ADD_ON_DENTIST} is already committed.`);
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText('Reason for double booking');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), ADD_ON_OVERRIDE_REASON);
    const cursor = await page.fetchCursor();
    await page.press('Enter');

    const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
    assert.equal(booking.ok, true);
    const sent = JSON.parse(booking.requestBody) as {
      starts_local: string;
      plan_item_ids?: string[];
      double_booking_override?: string;
    };
    assert.equal(sent.starts_local, `${today}T${ADD_ON_TIME}:00`);
    assert.equal(sent.plan_item_ids?.length, 1);
    assert.equal(sent.double_booking_override, ADD_ON_OVERRIDE_REASON);
    const booked = JSON.parse(booking.responseBody) as { appointment_id: string };

    assert.equal(await shownDate(), today);
    await assertRail(before + CROWN_FEE);

    const crown = await landedVisit(page, booked.appointment_id, {
      date: today,
      time: ADD_ON_TIME,
      chair: ADD_ON_CROWN_CHAIR,
    });
    assert.ok(crown.starts_local > hygiene.ends_local);
    assert.equal(crown.items.length, 1);
    assert.equal(crown.items[0].code, 'DEMO-CRN');
    assert.equal(crown.items[0].fee_cents, CROWN_FEE);
    assert.deepEqual(
      crown.provider_segments.map((segment) => [segment.role, segment.provider_name]),
      [['dentist', ADD_ON_DENTIST]],
    );

    const afterBook = await liveBook(page);
    assert.equal(afterBook.date, today);
    const patientVisits = afterBook.appointments.filter((entry) => entry.patient_name === ADD_ON_PATIENT);
    assert.equal(patientVisits.length, 2);
    await expect(page.getByRole('button', { name: new RegExp(`^${ADD_ON_PATIENT},`) })).toHaveCount(2);

    const crownCard = cardById(booked.appointment_id);
    await expect(crownCard).toBeVisible();
    await expect(crownCard).toHaveAttribute('aria-pressed', 'true');
    await expect(crownCard.locator('.clinicians')).toHaveText(ADD_ON_DENTIST);
    assert.equal(await columnNameOf(booked.appointment_id), ADD_ON_CROWN_CHAIR);
    await expect(page.getByTestId('panel-name')).toHaveText(ADD_ON_PATIENT);
    await expect(page.getByTestId('panel-chair')).toHaveText(`${ADD_ON_CROWN_CHAIR} · Crown / endo`);
    assert.equal(await panelProvider(), ADD_ON_DENTIST);
    await expect(page.getByTestId('plan-line')).toHaveCount(1);
    await expect(page.getByTestId('plan-line')).toHaveText('#14 · DEMO-CRN · Crown · $1450.00');

    const seatedHygiene = patientVisits.find((entry) => entry.appointment_id === hygiene.appointment_id);
    assert.ok(seatedHygiene);
    assert.equal(seatedHygiene.flow, 'seated');
    assert.equal(seatedHygiene.starts_local, hygiene.starts_local);
    assert.equal(seatedHygiene.ends_local, hygiene.ends_local);
    assert.equal(seatedHygiene.operatory_id, hygiene.operatory_id);
    assert.equal(
      seatedHygiene.provider_segments.find((segment) => segment.role === 'hygienist')?.provider_name,
      ADD_ON_HYGIENIST,
    );
    assert.equal(await columnNameOf(hygiene.appointment_id), ADD_ON_HYGIENE_CHAIR);
    await expect(hygieneCard.locator('.chip')).toHaveText('In chair');
    await expect(hygieneCard.locator('.clinicians')).toHaveText(`${ADD_ON_HYGIENIST} · ${ADD_ON_DENTIST}`);
  } finally {
    await undoWrites(page, writeCursor);
  }
});
