import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  ChartSummaryPayload,
  DayBookPayload,
  LabPayload,
  OfficeProviderPayload,
  ProcedureCodeCatalogPayload,
} from '../src/lib/api/types.ts';
import { dueDay } from '../src/lib/chart/labCase.ts';
import { shiftDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { firstOfficeId, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID, findPatientByKeys } from './emergency.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-lab-day-before', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const LATE_PATIENT = 'Maren Solberg';
const RESCHEDULE_PATIENT = 'Lowell Ahern';
const MATERIAL = 'Zirconia';
const EMERGENCY_MINUTES = 30;
const SEAT_TIME = '10:00';
const OVERRIDE_REASON = 'Lab seat test booking';

async function tokenFor(userId: string): Promise<string> {
  const response = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: userId }),
  });
  assert.equal(response.ok, true, `POST /api/session failed for ${userId}: ${response.status}`);
  for (const header of response.headers.getSetCookie()) {
    const match = /^session=([^;]+)/.exec(header);
    if (match) return match[1];
  }
  throw new Error(`POST /api/session returned no session cookie for ${userId}`);
}

async function apiAs(token: string, path: string, body?: unknown): Promise<{ ok: boolean; status: number; body: unknown }> {
  const response = await page.request(path, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { 'content-type': 'application/json', cookie: `session=${token}` },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await response.text();
  let parsed: unknown = null;
  if (text !== '') {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = text;
    }
  }
  return { ok: response.ok, status: response.status, body: parsed };
}

async function personNamed(token: string, name: string): Promise<{ patient_id: string; chart_id: string }> {
  const response = await apiAs(token, `/api/people?q=${encodeURIComponent(name)}`);
  assert.equal(response.ok, true);
  const found = (response.body as Array<{ display_name: string; patient_id: string; chart_id: string | null }>).find(
    (entry) => entry.display_name === name && entry.chart_id !== null,
  );
  assert.ok(found && found.chart_id, `no patient named ${name}`);
  return { patient_id: found.patient_id, chart_id: found.chart_id };
}

async function bookVisitAs(token: string, patientId: string, officeId: string, day: string): Promise<string> {
  const book = await apiAs(token, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${day}`);
  assert.equal(book.ok, true, JSON.stringify(book.body));
  const chairs = (book.body as DayBookPayload).operatories;
  const providers = await apiAs(token, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(providers.ok, true, JSON.stringify(providers.body));
  const dentists = (providers.body as OfficeProviderPayload[]).filter((entry) => entry.provider_role === 'dentist');
  const send = (operatoryId: string, providerId: string, override: string | null) =>
    apiAs(token, '/api/appointments', {
      idempotency_key: crypto.randomUUID(),
      patient_id: patientId,
      office_id: officeId,
      appointment_type_id: EMERGENCY_TYPE_ID,
      starts_local: `${day}T${SEAT_TIME}:00`,
      minutes: EMERGENCY_MINUTES,
      operatory_id: operatoryId,
      provider_id: providerId,
      exam_dentist_id: null,
      ...(override === null ? {} : { double_booking_override: override }),
    });
  for (const override of [null, OVERRIDE_REASON]) {
    for (const chair of chairs) {
      for (const provider of dentists) {
        const booked = await send(chair.id, provider.id, override);
        if (booked.ok) return (booked.body as { appointment_id: string }).appointment_id;
      }
    }
  }
  throw new Error(`could not book visit for ${patientId} on ${day}`);
}

test('W15-04: treatment coordinator checks Lab not back on tomorrow, converts late bridge to try-in, records patient told, and assistant links new seat visit', async () => {
  await openDayBook(page, DEMO_USERS.treatmentCoordinator);
  const tcToken = await tokenFor(DEMO_USERS.treatmentCoordinator);
  const officeId = await firstOfficeId(page);
  const today = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const tomorrow = shiftDate(today, 1);
  const newSeatDay = shiftDate(today, 3);
  const maren = await personNamed(tcToken, LATE_PATIENT);

  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'g', 'n']);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', tomorrow);

  await pressSequence(page, ['Control+Space', 'g', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Needs attention');
  await expect(page.getByTestId('menu-row-lab_overdue')).toContainText('Lab not back (1)');
  await page.press('l');

  await expect(page.getByTestId('attention-filter')).toHaveAttribute('data-queue', 'lab_overdue');
  await expect(page.getByTestId('attention-filter')).toContainText('Lab not back');

  const highlighted = page.locator('[data-testid="appointment-card"][data-dimmed="false"]');
  await expect(highlighted).toHaveCount(1);
  await expect(highlighted).toContainText(LATE_PATIENT);
  assert.ok((await page.locator('[data-testid="appointment-card"][data-dimmed="true"]').count()) > 0);

  const tomorrowBook = await liveBook(page);
  const lateVisit = tomorrowBook.appointments.find((entry) => entry.patient_name === LATE_PATIENT);
  assert.ok(lateVisit, 'tomorrow demo book has no visit for Maren Solberg');
  await selectVisitWithKeys(page, lateVisit);

  const dueText = dueDay(today, tomorrow);
  await expect(page.getByTestId('panel-lab')).toHaveText(`Lab not back · #12 #13 #14 · Dental Arts 312-555-0142 · due ${dueText}`);
  await expect(page.getByTestId('panel-lab-call')).toHaveText('Call Maren Solberg 3125550199');

  const tryInPrompt = 'Make the 2:30 visit a try-in for #12 #13 #14? The case needs a new seat visit.';
  const escCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Try-in');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(tryInPrompt);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  const cancelledPosts = (await page.fetchLog())
    .slice(escCursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes('/try-in'));
  assert.deepEqual(cancelledPosts, []);

  const tryInCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 't']);
  await confirmWithY(page, 'Try-in', tryInPrompt);
  const tryInPost = await waitForFetch(page, tryInCursor, '/try-in', 'POST');
  assert.equal(tryInPost.status, 200);
  await expect(page.getByTestId('appointment-toast')).toContainText('Made the 2:30 visit a try-in for #12 #13 #14.');
  const cardTryIn = page.locator(
    `[data-testid="appointment-card"][data-appointment-id="${lateVisit.appointment_id}"] [data-testid="card-try-in"]`,
  );
  await expect(cardTryIn).toHaveText('Try-in');

  const contactCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Patient told');
  await page.press('t');
  const contactPost = await waitForFetch(page, contactCursor, '/patient-contacts', 'POST');
  assert.equal(contactPost.status, 200);
  await expect(page.getByTestId('appointment-toast')).toContainText('Recorded for Maren Solberg: notified of lab delay.');

  const updatedBook = await liveBook(page);
  const updatedVisit = updatedBook.appointments.find((entry) => entry.appointment_id === lateVisit.appointment_id);
  assert.equal(updatedVisit?.lab?.is_try_in, true);
  assert.deepEqual(updatedVisit?.lab?.allowed_actions, ['record_contact']);

  const newSeatId = await bookVisitAs(tcToken, maren.patient_id, officeId, newSeatDay);
  try {
    await page.signInAs(DEMO_USERS.dentalAssistant);
    await page.open(`/#chart=${encodeURIComponent(maren.chart_id)}`);
    await page.waitUntilAll(
      [
        page.getByTestId('odontogram').probe('result.found && result.visible'),
        page.getByTestId('quick-line').probe('result.found && result.visible'),
      ],
      'the chart to be visible',
    );
    const astToken = await tokenFor(DEMO_USERS.dentalAssistant);
    const beforeLink = await apiAs(astToken, `/api/charts/${maren.chart_id}/summary`);
    assert.equal(beforeLink.ok, true);
    const bridgeCase = (beforeLink.body as ChartSummaryPayload).lab_cases[0];
    assert.ok(bridgeCase);
    const itemsLine = bridgeCase.items.map((item) => item.item_text).join(', ');
    const seatLabel = dueDay(newSeatDay, today);

    const linkCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'r', 'k', 'v']);
    await expect(page.getByTestId('menu-title')).toHaveText('Seat visit');
    await expect(page.getByTestId(`menu-row-${newSeatId}`)).toBeVisible();
    await page.press('1');
    await confirmWithY(page, 'Seat visit', `Link ${itemsLine} to the seat visit on ${seatLabel} for ${LATE_PATIENT}?`);
    const linkPost = await waitForFetch(page, linkCursor, '/commands', 'POST');
    assert.equal(linkPost.status, 200);
    await expect(page.getByTestId('chart-toast')).toContainText(
      `Linked ${itemsLine} to the seat visit on ${seatLabel} for ${LATE_PATIENT}`,
    );

    const afterLink = await apiAs(astToken, `/api/charts/${maren.chart_id}/summary`);
    assert.equal(afterLink.ok, true);
    assert.equal((afterLink.body as ChartSummaryPayload).lab_cases[0]?.visit_date, newSeatDay);
  } finally {
    await apiAs(tcToken, `/api/appointments/${newSeatId}/cancel`, {
      idempotency_key: crypto.randomUUID(),
      reason: 'Cleanup after test',
    });
  }
});

test('W15-04: rescheduling a linked seat visit from before due date to on or after due date clears the early warning', async () => {
  await openDayBook(page, DEMO_USERS.treatmentCoordinator);
  const tcToken = await tokenFor(DEMO_USERS.treatmentCoordinator);
  const clinicianToken = await tokenFor(DEMO_USERS.clinician);
  const officeId = await firstOfficeId(page);
  const today = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);

  const patient = await personNamed(clinicianToken, RESCHEDULE_PATIENT);
  const labsResponse = await apiAs(clinicianToken, '/api/labs');
  assert.equal(labsResponse.ok, true);
  const dentalArts = (labsResponse.body as LabPayload[]).find((entry) => entry.name === 'Dental Arts');
  assert.ok(dentalArts);
  const dueOn = dentalArts.due_on;
  const earlyDay = shiftDate(today, 2);
  assert.ok(earlyDay < dueOn, `expected ${earlyDay} before ${dueOn}`);

  const catalogResponse = await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/procedure-codes`);
  assert.equal(catalogResponse.ok, true);
  const crownCode = (catalogResponse.body as ProcedureCodeCatalogPayload).codes.find((entry) => entry.code === 'DEMO-RET');
  assert.ok(crownCode, 'demo has no retainer code');
  const planned = await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/commands`, {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'plan_items',
        items: [
          {
            procedure_code_id: crownCode.id,
            phase: 1,
            target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
            material: null,
            alloy: null,
          },
        ],
      },
    ],
  });
  assert.equal(planned.ok, true, JSON.stringify(planned.body));
  const summaryAfterPlan = await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/summary`);
  assert.equal(summaryAfterPlan.ok, true);
  const planItem = (summaryAfterPlan.body as ChartSummaryPayload).plan?.items.find((item) => item.target === '19');
  assert.ok(planItem);

  const providersResponse = await apiAs(clinicianToken, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(providersResponse.ok, true);
  const dentist = (providersResponse.body as OfficeProviderPayload[]).find((entry) => entry.provider_role === 'dentist');
  assert.ok(dentist);

  const visitId = await bookVisitAs(tcToken, patient.patient_id, officeId, earlyDay);
  const sent = await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/commands`, {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'send_lab_case',
        plan_item_ids: [planItem.plan_item_id],
        lab_id: dentalArts.id,
        provider_id: dentist.id,
        material: MATERIAL,
        impression_on: today,
        impression_method: 'impression',
        due_on: dueOn,
        appointment_id: visitId,
      },
    ],
  });
  assert.equal(sent.ok, true, JSON.stringify(sent.body));
  const sentSummary = await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/summary`);
  assert.equal(sentSummary.ok, true);
  const caseId = (sentSummary.body as ChartSummaryPayload).lab_cases.find((entry) =>
    entry.items.some((item) => item.plan_item_id === planItem.plan_item_id),
  )?.id;
  assert.ok(caseId);

  const cleanupCursor = await page.fetchCursor();
  try {
    await page.startKeyboardOnly();

    await findPatientByKeys(page, RESCHEDULE_PATIENT);
    await page.press('n');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', earlyDay);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute(
      'data-appointment-id',
      visitId,
    );

    const earlyBook = await liveBook(page);
    const visit = earlyBook.appointments.find((entry) => entry.appointment_id === visitId);
    assert.ok(visit, `visit ${visitId} not on ${earlyDay}`);
    assert.equal(visit.lab?.due_on, dueOn);

    const dueText = dueDay(dueOn, earlyDay);
    const stillEarlyDay = shiftDate(dueOn, -1);
    const escCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Date');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), stillEarlyDay);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Time');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '11:00');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Reschedule');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
      new RegExp(`^Reschedule ${RESCHEDULE_PATIENT} to ${stillEarlyDay} 11:00 · .+\\? Before lab due ${dueText}\\.$`),
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(
      (await page.fetchLog()).slice(escCursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/reschedule')),
      [],
    );

    const moveCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Date');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), dueOn);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Time');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '11:00');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Chair');
    await page.press('1');
    const moved = await waitForFetch(page, moveCursor, '/reschedule', 'POST');
    assert.equal(moved.status, 200);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${RESCHEDULE_PATIENT}.`);

    await findPatientByKeys(page, RESCHEDULE_PATIENT);
    await page.press('n');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', dueOn);
    await expect(page.locator('[data-testid="appointment-card"][aria-pressed="true"]')).toHaveAttribute(
      'data-appointment-id',
      visitId,
    );

    const movedBook = await liveBook(page);
    const movedVisit = movedBook.appointments.find((entry) => entry.appointment_id === visitId);
    assert.ok(movedVisit, `rescheduled visit ${visitId} not on ${dueOn}`);
    assert.equal(movedVisit.lab?.overdue, false);
    await expect(page.getByTestId('panel-lab')).toHaveText(`Lab sent · due ${dueDay(dueOn, dueOn)}`);
  } finally {
    await undoWrites(page, cleanupCursor);
    await apiAs(clinicianToken, `/api/charts/${patient.chart_id}/commands`, {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'receive_lab_case', lab_case_id: caseId }],
    });
    await apiAs(tcToken, `/api/appointments/${visitId}/cancel`, {
      idempotency_key: crypto.randomUUID(),
      reason: 'Cleanup after test',
    });
  }
});
