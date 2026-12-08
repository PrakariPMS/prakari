import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { AppointmentPayload, CancelledVisitPayload } from '../src/lib/api/types.ts';
import { clock, meridiem, shortDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { pageJson, signIn } from './chart.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  visitAllowing,
  visitCard,
} from './keyboard.ts';

const page = new Browser('prakari-unscheduled', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const keyboardTest = bindKeyboardTests(page);

const UNTYPED_ROW: CancelledVisitPayload = {
  appointment_id: '01JZ0000000000000000UNTYPD',
  chart_id: '01JZ00000000000000000CHART',
  patient_id: '01JZ0000000000000000PATNT0',
  patient_name: 'Una Untyped',
  office_id: '01JZ00000000000000000OFFIC',
  starts_local: '2031-07-08T11:40:00',
  ends_local: '2031-07-08T12:25:00',
  status: 'no-show',
  cancel_reason: null,
  appointment_type_id: null,
  allowed_actions: [],
};

async function cancelWithKeys(): Promise<AppointmentPayload> {
  const visit = await visitAllowing(page, 'cancel');
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${visit.patient_name} at`);
  await page.press('Enter');
  await expect(visitCard(page, visit)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${visit.patient_name}`);
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(unscheduledRow(visit.appointment_id)).toHaveCount(1);
  return visit;
}

function unscheduledRow(appointmentId: string) {
  return page.locator(`[data-testid="unscheduled-row"][data-appointment="${appointmentId}"]`);
}

async function closeMenu(): Promise<void> {
  for (let attempt = 0; attempt < 5; attempt += 1) {
    if ((await page.getByTestId('command-menu').count()) === 0) return;
    await page.press('Escape');
  }
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

async function highlightRow(id: string): Promise<void> {
  const row = page.getByTestId(`menu-row-${id}`);
  await expect(row).toBeVisible();
  for (let step = 0; step < 40; step += 1) {
    if ((await row.attribute('class'))?.split(' ').includes('hi')) return;
    await page.press('ArrowDown');
  }
  throw new Error(`${id} was never highlighted`);
}

async function chooseUnscheduledRow(appointmentId: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'u']);
  await expect(page.getByTestId('menu-title')).toHaveText('Unscheduled and ASAP');
  await highlightRow(`cancelled:${appointmentId}`);
  await page.press('Enter');
}

async function rebookRequests(cursor: number): Promise<number> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.endsWith('/rebook')).length;
}

keyboardTest('a cancelled visit appears in Unscheduled and rebooking it by keys places a card and removes it from the list', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cancelled = await cancelWithKeys();
  const row = unscheduledRow(cancelled.appointment_id);
  await expect(row).toContainText(cancelled.patient_name);
  await expect(row).toContainText('Cancelled');
  await expect(row).toHaveAttribute('data-rebook', 'true');
  const cursor = await page.fetchCursor();
  await chooseUnscheduledRow(cancelled.appointment_id);
  await expect(page.getByTestId('menu-title')).toHaveText(cancelled.patient_name);
  await expect(page.getByTestId('menu-row-rebook')).toBeVisible();
  await page.press('Enter');
  for (let step = 0; step < 6; step += 1) {
    if ((await page.getByTestId('menu-title').text()) === 'Opening') break;
    await page.press('Enter');
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('Enter');
  const posted = await waitForFetch(page, cursor, '/rebook', 'POST');
  assert.equal(posted.ok, true);
  const body = JSON.parse(posted.responseBody) as { appointment_id: string };
  assert.notEqual(body.appointment_id, cancelled.appointment_id);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Rebooked ${cancelled.patient_name}.`);
  await expect(page.locator(`[data-testid="appointment-card"][data-appointment-id="${body.appointment_id}"]`)).toHaveCount(1);
  await expect(page.getByTestId('panel-name')).toHaveText(cancelled.patient_name);
  await expect(unscheduledRow(cancelled.appointment_id)).toHaveCount(0);
});

keyboardTest('escape at the list, the action and the opening step posts nothing and keeps the visit in Unscheduled', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cancelled = await cancelWithKeys();
  const cursor = await page.fetchCursor();

  await pressSequence(page, ['Control+Space', 'g', 'u']);
  await expect(page.getByTestId('menu-title')).toHaveText('Unscheduled and ASAP');
  await closeMenu();
  assert.equal(await rebookRequests(cursor), 0);

  await chooseUnscheduledRow(cancelled.appointment_id);
  await expect(page.getByTestId('menu-row-rebook')).toBeVisible();
  await closeMenu();
  assert.equal(await rebookRequests(cursor), 0);

  await chooseUnscheduledRow(cancelled.appointment_id);
  await page.press('Enter');
  for (let step = 0; step < 6; step += 1) {
    if ((await page.getByTestId('menu-title').text()) === 'Opening') break;
    await page.press('Enter');
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await closeMenu();
  assert.equal(await rebookRequests(cursor), 0);
  await expect(unscheduledRow(cancelled.appointment_id)).toHaveCount(1);
});

async function rebookToOpeningStep(appointmentId: string): Promise<void> {
  await chooseUnscheduledRow(appointmentId);
  await page.press('Enter');
  for (let step = 0; step < 6; step += 1) {
    if ((await page.getByTestId('menu-title').text()) === 'Opening') break;
    await page.press('Enter');
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
}

keyboardTest('a refused rebook shows the server sentence as the toast and keeps the visit in Unscheduled', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cancelled = await cancelWithKeys();
  await page.setFetchRules([
    {
      urlIncludes: '/rebook',
      method: 'POST',
      respond: { status: 409, body: { error: 'already_replaced', message: 'That visit has already been rebooked.' } },
    },
  ]);
  await rebookToOpeningStep(cancelled.appointment_id);
  await page.press('Enter');
  await expect(page.getByTestId('appointment-toast')).toHaveText('That visit has already been rebooked.');
  await expect(unscheduledRow(cancelled.appointment_id)).toHaveCount(1);
});

keyboardTest('a double-booked rebook offers the override under the server sentence and escape then posts nothing more', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cancelled = await cancelWithKeys();
  const sentence = 'Dr. Stub Refusal is already committed.';
  await page.setFetchRules([
    {
      urlIncludes: '/rebook',
      method: 'POST',
      respond: {
        status: 409,
        body: { error: 'resource_already_reserved', message: sentence, role: 'dentist', override_allowed: true, conflicts: [] },
      },
    },
  ]);
  await rebookToOpeningStep(cancelled.appointment_id);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(sentence);
  await expect(page.getByTestId('menu-row-override')).toBeVisible();
  const cursor = await page.fetchCursor();
  await closeMenu();
  assert.equal(await rebookRequests(cursor), 0);
  await expect(unscheduledRow(cancelled.appointment_id)).toHaveCount(1);
});

keyboardTest('a cancelled visit whose allowed actions leave out rebook is not offered Rebook and nothing is posted', async () => {
  await signIn(page);
  await page.setFetchRules([
    { urlIncludes: '/api/cancelled-visits', method: 'GET', respond: { body: [UNTYPED_ROW] } },
  ]);
  await page.reload();
  const row = unscheduledRow(UNTYPED_ROW.appointment_id);
  await expect(row).toContainText('Una Untyped');
  await expect(row).toContainText('No-show');
  await expect(row).toHaveAttribute('data-rebook', 'false');
  const cursor = await page.fetchCursor();
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g', 'u']);
  await expect(page.getByTestId('menu-title')).toHaveText('Unscheduled and ASAP');
  await highlightRow(`cancelled:${UNTYPED_ROW.appointment_id}`);
  await page.press('Enter');
  await expect(page.getByTestId('appointment-toast')).toContainText('No action is available for this visit.');
  await expect(page.getByTestId('menu-row-rebook')).toHaveCount(0);
  assert.equal(await rebookRequests(cursor), 0);
});

keyboardTest('the Needs attention menu row filters the schedule to one queue, dims every other card and shows the pill until it is removed', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const cards = book.appointments.filter((card) => card.status !== 'cancelled');
  const matching = cards.filter((card) => card.confirmation === 'unconfirmed' && card.allowed_actions.includes('confirm'));
  assert.ok(matching.length > 0 && matching.length < cards.length);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Needs attention');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText(`Unconfirmed (${matching.length})`);
  await page.press('u');
  await expect(page.getByTestId('attention-filter')).toContainText('Unconfirmed');
  await expect(page.locator('[data-testid="appointment-card"][data-dimmed="true"]')).toHaveCount(cards.length - matching.length);
  await expect(page.locator('[data-testid="appointment-card"][data-dimmed="false"]')).toHaveCount(matching.length);
  await pressSequence(page, ['Control+Space', 'g', 'x']);
  await expect(page.getByTestId('attention-filter')).toHaveCount(0);
  await expect(page.locator('[data-testid="appointment-card"][data-dimmed="true"]')).toHaveCount(0);
});

it('the rail queue button filters the grid and clicking it again restores every card', async () => {
  await guard(page, 'rail queue', async () => {
    await signIn(page);
    const book = await liveBook(page);
    const cards = book.appointments.filter((card) => card.status !== 'cancelled');
    const matching = cards.filter((card) => card.time_review);
    const queue = page.locator('[data-testid="attention-queue"][data-queue="time_review"]');
    await expect(queue).toHaveAttribute('data-count', String(matching.length));
    const unconfirmed = page.locator('[data-testid="attention-queue"][data-queue="unconfirmed"]');
    await unconfirmed.click();
    await expect(page.getByTestId('attention-filter')).toHaveAttribute('data-queue', 'unconfirmed');
    await expect(unconfirmed).toHaveAttribute('aria-pressed', 'true');
    const kept = cards.filter((card) => card.confirmation === 'unconfirmed' && card.allowed_actions.includes('confirm'));
    await expect(page.locator('[data-testid="appointment-card"][data-dimmed="true"]')).toHaveCount(cards.length - kept.length);
    await page.getByTestId('attention-filter-remove').click();
    await expect(page.getByTestId('attention-filter')).toHaveCount(0);
    await expect(page.locator('[data-testid="appointment-card"][data-dimmed="true"]')).toHaveCount(0);
  });
});

function unscheduledText(visit: AppointmentPayload, reason?: string): string {
  const day = shortDate(visit.starts_local.slice(0, 10)).replace(/, \d{4}$/, '');
  const minutes = Number(visit.starts_local.slice(11, 13)) * 60 + Number(visit.starts_local.slice(14, 16));
  const label = `${visit.patient_name} · ${day}, ${clock(minutes)} ${meridiem(minutes)} · Cancelled`;
  return reason === undefined ? label : `${label} · ${reason}`;
}

async function cancelVisit(appointmentId: string, body: { reason?: string }): Promise<string> {
  const response = await pageJson(page, `/api/appointments/${encodeURIComponent(appointmentId)}/cancel`, {
    method: 'POST',
    body,
  });
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const eventId = (response.body as { event_id?: unknown }).event_id;
  assert.equal(typeof eventId, 'string');
  assert.equal((eventId as string).length, 26);
  return eventId as string;
}

it('a visit cancelled for a schedule conflict shows that reason on its Unscheduled row and a visit cancelled without one shows none', async () => {
  await guard(page, 'cancel reason on the unscheduled rail', async () => {
    const undone: Array<{ appointmentId: string; eventId: string }> = [];
    try {
      await signIn(page);
      const book = await liveBook(page);
      const visits = book.appointments.filter((card) => card.allowed_actions.includes('cancel'));
      assert.ok(visits.length >= 2);
      const withReason = visits[0];
      const withoutReason = visits[1];
      assert.ok(withReason !== undefined && withoutReason !== undefined);
      undone.push({
        appointmentId: withReason.appointment_id,
        eventId: await cancelVisit(withReason.appointment_id, { reason: 'schedule_conflict' }),
      });
      undone.push({
        appointmentId: withoutReason.appointment_id,
        eventId: await cancelVisit(withoutReason.appointment_id, {}),
      });
      await page.reload();
      await expect(page.locator('[data-testid="daybook-bar"][data-permissions-read="true"]')).toBeVisible();
      await expect(unscheduledRow(withReason.appointment_id)).toHaveText(unscheduledText(withReason, 'schedule conflict'));
      await expect(unscheduledRow(withoutReason.appointment_id)).toHaveText(unscheduledText(withoutReason));
    } finally {
      for (const row of undone) {
        const response = await pageJson(
          page,
          `/api/appointments/${encodeURIComponent(row.appointmentId)}/undo`,
          { method: 'POST', body: { event_id: row.eventId } },
        );
        assert.equal(response.status, 200, JSON.stringify(response.body));
      }
    }
  });
});
