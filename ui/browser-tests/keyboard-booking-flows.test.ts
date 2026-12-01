import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { BookablePlanItemPayload, ChartSummaryPayload, ProcedureCodeCatalogPayload, ReportPayload } from '../src/lib/api/types.ts';
import { itemState } from '../src/lib/chart/planCard.ts';
import { NO_ACCEPTED_PLAN_ITEMS } from '../src/lib/menu/booking.ts';
import { cardRange, minutesOfDay, shiftDate, shortDate, visitTimes } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, delay, openChartAsClinician, pageJson, PROCEDURE_PROVIDER, signIn } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { dayBookOf, findPatientByKeys, openAt } from './emergency.ts';
import { bindKeyboardTests, highlightedOpening, landedVisit, liveBook, parseOpening, pressSequence, runKeyboardTest, selectVisitWithKeys, typeIntoFocused, visitNamed } from './keyboard.ts';

const page = new Browser('prakari-keyboard-booking-flows', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-emergency-zone', () => {
  const test = bindKeyboardTests(page);

  const FIRST_PATIENT = 'Wren Ashdown';

  const SECOND_PATIENT = 'Soren Vale';

  const ORDINARY_PATIENT = 'Marisol Vega';

  const CALL_TIME = '08:30';

  const ZONE_TIME = '16:00';

  const ZONE_CHAIR = 'Op 3';

  const ZONE_HINT = 'Reserved slot';

  const TODAY_PROVIDER = 'Hannah Brooks, RDH';

  const NEXT_DAY_PROVIDER = 'Dr. Naomi Abernathy';

  const REPORT_TIME = '4:00 PM';

  const REPORT_LABELS = ['Date', 'Time', 'Patient', 'Provider', 'Chair', 'Status', 'Visits'];

  function reportCell(key: string, column: string) {
    return page.locator(`[data-testid="report-row"][data-key="${key}"] td[data-column="${column}"]`);
  }

  async function openEmergencyOpenings(patientName: string): Promise<void> {
    await findPatientByKeys(page, patientName);
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('e');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await expect(page.getByTestId('menu-row-slot:0')).toBeVisible();
  }

  test('W2-05: protected emergency slot books without override, immediately offers the next protected emergency slot when used, and appears separately on Emergency visits', async () => {
    const opened = await openAt(page, DEMO_USERS.stockFrontDesk, CALL_TIME);
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const nextDay = shiftDate(opened.day, 1);

    const book = await dayBookOf(page, opened.officeId, opened.day);
    const emergencyZone = book.zones.find((zone) => zone.appointment_type_name === 'Emergency');
    assert.ok(emergencyZone, 'expected a seeded Emergency zone on today');
    assert.equal(emergencyZone.starts_local, `${opened.day}T16:00:00`);
    assert.equal(emergencyZone.ends_local, `${opened.day}T16:40:00`);
    assert.equal(emergencyZone.resource.kind, 'operatory');
    assert.equal(emergencyZone.resource_name, ZONE_CHAIR);
    const ordinary = book.appointments.find(
      (visit) => visit.patient_name === ORDINARY_PATIENT && visit.appointment_type?.is_emergency !== true,
    );
    assert.ok(ordinary, `expected ${ORDINARY_PATIENT} to have an ordinary visit today`);

    const beforeReport = await pageJson(page, '/api/reports/emergency_visits');
    assert.equal(beforeReport.status, 200, JSON.stringify(beforeReport.body));
    const beforeCount = (beforeReport.body as ReportPayload).rows.length;

    await page.startKeyboardOnly();

    await openEmergencyOpenings(FIRST_PATIENT);
    const firstSlot = page.getByTestId('menu-row-slot:0');
    await expect(firstSlot).toHaveClass(/hi/);
    await expect(firstSlot.locator('.label')).toHaveText(`${opened.day} ${ZONE_TIME} · ${TODAY_PROVIDER} · ${ZONE_CHAIR}`);
    await expect(firstSlot.locator('.hint')).toHaveText(ZONE_HINT);
    const firstOpening = await highlightedOpening(page);
    assert.deepEqual(firstOpening, { date: opened.day, time: ZONE_TIME, chair: ZONE_CHAIR });

    const postCursor = await page.fetchCursor();
    await page.press('Enter');
    const posted = await waitForFetch(page, postCursor, '/api/appointments', 'POST');
    assert.equal(posted.status, 200, posted.responseBody);
    const requestBody = JSON.parse(posted.requestBody) as { double_booking_override?: string | null };
    assert.equal(requestBody.double_booking_override, undefined);
    const responseBody = JSON.parse(posted.responseBody) as {
      appointment_id: string;
      event_id: string;
      warnings: unknown[];
    };
    assert.deepEqual(responseBody.warnings, []);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Booked ${FIRST_PATIENT}.`);
    const toastText = await page.getByTestId('appointment-toast').text();
    assert.equal(toastText.includes('Outside preference zone'), false, `unexpected zone warning: ${toastText}`);
    await landedVisit(page, responseBody.appointment_id, firstOpening);

    await openEmergencyOpenings(SECOND_PATIENT);
    const nextSlot = page.getByTestId('menu-row-slot:0');
    await expect(nextSlot).toHaveClass(/hi/);
    await expect(nextSlot.locator('.label')).toHaveText(`${nextDay} ${ZONE_TIME} · ${NEXT_DAY_PROVIDER} · ${ZONE_CHAIR}`);
    await expect(nextSlot.locator('.hint')).toHaveText(ZONE_HINT);
    const nextOpening = await highlightedOpening(page);
    assert.deepEqual(nextOpening, { date: nextDay, time: ZONE_TIME, chair: ZONE_CHAIR });
    const remainingLabels = await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents();
    assert.equal(
      remainingLabels.some((label) => label.startsWith(opened.day)),
      false,
      `expected today's consumed emergency slot to be gone: ${JSON.stringify(remainingLabels.slice(0, 5))}`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 't', 'y']);
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'emergency_visits');
    await expect(page.getByTestId('report-title')).toHaveText('Emergency visits');
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
      REPORT_LABELS,
    );
    await expect(page.getByTestId('report-row')).toHaveCount(beforeCount + 1);
    await expect(reportCell(responseBody.appointment_id, 'date')).toHaveText(shortDate(opened.day));
    await expect(reportCell(responseBody.appointment_id, 'time')).toHaveText(REPORT_TIME);
    await expect(reportCell(responseBody.appointment_id, 'patient')).toHaveText(FIRST_PATIENT);
    await expect(reportCell(responseBody.appointment_id, 'provider')).toHaveText(TODAY_PROVIDER);
    await expect(reportCell(responseBody.appointment_id, 'chair')).toHaveText(ZONE_CHAIR);
    await expect(reportCell(responseBody.appointment_id, 'status')).toHaveText('Scheduled');
    await expect(reportCell(responseBody.appointment_id, 'visits')).toHaveText('1');
    await expect(page.locator(`[data-testid="report-row"][data-key="${ordinary.appointment_id}"]`)).toHaveCount(0);
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
  });
});

describe('booking-history', () => {
  const test = bindKeyboardTests(page);

  const ABSENT_QUERY = 'Brandvold';

  const ABSENT_NAME = 'Odette Brandvold';

  const ABSENT_HYGIENIST = 'Mei Tanaka, RDH';

  const ABSENT_VISIT_MONTHS_AGO = 27;

  const ABSENT_RADIOGRAPH_MONTHS_AGO = 29;

  const ABSENT_PLAN_ROW = '#4 · DEMO-BLD Core buildup';

  const ABSENT_ITEM_CODE = 'DEMO-BLD';

  const ABSENT_PANEL_LINE = '#4 · DEMO-BLD · Core buildup · $350.00';

  const EMPTY_QUERY = 'Kessler';

  const EMPTY_NAME = 'Perrin Kessler';

  const EMPTY_NOTE = 'No completed visit · No hygienist on record · No radiographs';

  function subtractMonths(isoDate: string, months: number): string {
    const [year, month, day] = isoDate.split('-').map(Number);
    const first = new Date(Date.UTC(year, month - 1 - months, 1));
    const lastDay = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
    return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, lastDay)))
      .toISOString()
      .slice(0, 10);
  }

  async function todayOnSchedule(): Promise<string> {
    const value = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(value !== null && /^\d{4}-\d{2}-\d{2}$/.test(value), `unexpected schedule date: ${String(value)}`);
    return value;
  }

  async function openBookingFor(query: string, fullName: string): Promise<void> {
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), query);
    await expect(
      page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(fullName) }),
    ).toBeVisible();
    await page.press('Enter');
    const bookRow = page.getByTestId('menu-row-patient.book');
    await expect(bookRow).toBeVisible();
    await expect(bookRow).not.toHaveClass(/dimmed/);
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  }

  test('the booking steps show the last visit, last hygienist and last radiographs of a long-absent patient, and the coordinator books one of the unscheduled items there', async () => {
    await signIn(page);
    const today = await todayOnSchedule();
    const expectedNote = `Last visit ${shortDate(subtractMonths(today, ABSENT_VISIT_MONTHS_AGO))} · Hygienist ${ABSENT_HYGIENIST} · Radiographs ${shortDate(subtractMonths(today, ABSENT_RADIOGRAPH_MONTHS_AGO))}`;
    const cursor = await page.fetchCursor();
    await page.startKeyboardOnly();
    try {
      await openBookingFor(ABSENT_QUERY, ABSENT_NAME);
      await expect(page.getByTestId('menu-note')).toHaveText(expectedNote);

      await page.press('r');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await expect(page.getByTestId('menu-note')).toHaveCount(0);
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Length');
      await expect(page.getByTestId('menu-note')).toHaveCount(0);
      await page.press('Enter');

      await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
      await expect(page.getByTestId('menu-note')).toHaveText(expectedNote);
      assert.deepEqual(
        (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim()),
        [ABSENT_PLAN_ROW, 'All', 'None'],
      );
      await page.press('b');

      await expect(page.getByTestId('menu-title')).toHaveText('Opening');
      await expect(page.getByTestId('menu-note')).toHaveCount(0);
      const opening = await highlightedOpening(page);
      const postCursor = await page.fetchCursor();
      await page.press('Enter');

      const booking = await waitForFetch(page, postCursor, '/api/appointments', 'POST');
      assert.equal(booking.ok, true, booking.responseBody);
      const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
      const visit = await landedVisit(page, booked.appointment_id, opening);
      assert.deepEqual(
        visit.items.map((item) => item.code),
        [ABSENT_ITEM_CODE],
      );
      const card = page.locator(
        `[data-testid="appointment-card"][data-appointment-id="${booked.appointment_id}"]`,
      );
      await expect(card).toHaveAttribute('aria-pressed', 'true');
      await expect(card.locator('.codes')).toHaveText(ABSENT_ITEM_CODE);
      await expect(page.getByTestId('panel-name')).toHaveText(ABSENT_NAME);
      await expect(page.getByTestId('plan-line')).toHaveText(ABSENT_PANEL_LINE);
    } finally {
      await undoWrites(page, cursor);
    }
  });

  test('a patient with no history reads the three empty phrases', async () => {
    await signIn(page);
    await page.startKeyboardOnly();
    await openBookingFor(EMPTY_QUERY, EMPTY_NAME);
    await expect(page.getByTestId('menu-note')).toHaveText(EMPTY_NOTE);
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  });

  test('a forbidden history read shows no note and still books', async () => {
    await signIn(page);
    const cursor = await page.fetchCursor();
    await page.setFetchRules([
      {
        method: 'GET',
        urlIncludes: '/booking-history',
        respond: { status: 403, body: { error: 'forbidden', message: 'Permission denied' } },
      },
    ]);
    await page.startKeyboardOnly();
    try {
      await openBookingFor(ABSENT_QUERY, ABSENT_NAME);
      await expect(page.getByTestId('menu-note')).toHaveCount(0);
      await page.press('r');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Length');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
      await expect(page.getByTestId('menu-note')).toHaveCount(0);
      await page.press('n');
      await expect(page.getByTestId('menu-title')).toHaveText('Opening');
      const opening = await highlightedOpening(page);
      const postCursor = await page.fetchCursor();
      await page.press('Enter');
      const booking = await waitForFetch(page, postCursor, '/api/appointments', 'POST');
      assert.equal(booking.ok, true, booking.responseBody);
      const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
      const visit = await landedVisit(page, booked.appointment_id, opening);
      assert.deepEqual(visit.items, []);
    } finally {
      await undoWrites(page, cursor);
    }
  });
});

describe('booking-type-code', () => {
  const PATIENT_QUERY = 'Pemberton';

  const PATIENT_NAME = 'Calla Pemberton';

  const PATIENT_CHART_NUMBER = 'C-1023';

  const PATIENT_PLAN_NAME = 'PPO';

  const NEW_PATIENT_TYPE_NAME = 'New patient / exam';

  const EXPECTED_CODE = 'D0150';

  type ProviderPlacement = {
    provider: string;
    codes: string;
  };

  async function placedInProviderColumns(appointmentId: string): Promise<ProviderPlacement[]> {
    const script = `(() => {
      const titles = Array.from(document.querySelectorAll('[data-testid="provider-header"] .title'), (node) => (node.textContent || '').trim());
      const columns = Array.from(document.querySelectorAll('[data-testid="provider-column"]'));
      const found = [];
      columns.forEach((column, index) => {
        column.querySelectorAll('[data-testid="appointment-card"][data-appointment-id=' + ${JSON.stringify(JSON.stringify(appointmentId))} + ']').forEach((card) => {
          const codes = card.querySelector('.codes');
          found.push({
            provider: titles[index] || '',
            codes: codes ? (codes.textContent || '').trim() : '',
          });
        });
      });
      return found;
    })()`;
    const data = await page.evalScript(script);
    assert.ok(Array.isArray(data.result), JSON.stringify(data.result));
    return data.result as ProviderPlacement[];
  }

  async function waitForProviderPlacement(appointmentId: string): Promise<ProviderPlacement[]> {
    const deadline = Date.now() + waitDeadline();
    let rows: ProviderPlacement[] = [];
    while (Date.now() < deadline) {
      rows = await placedInProviderColumns(appointmentId);
      if (rows.length > 0) return rows;
      await delay(50);
    }
    throw new Error(`visit ${appointmentId} did not appear in any provider column`);
  }

  it(
    "the coordinator books a new patient exam for an insured patient, it lands for 60 minutes in the dentist's column, the card shows D0150 and the panel shows the plan",
    () =>
      runKeyboardTest(
        page,
        "the coordinator books a new patient exam for an insured patient, it lands for 60 minutes in the dentist's column, the card shows D0150 and the panel shows the plan",
        async () => {
          await signIn(page);
          await page.startKeyboardOnly();
          let bookedAppointmentId: string | null = null;
          try {
            await page.press('/');
            await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
            await typeIntoFocused(page, page.getByTestId('menu-filter'), PATIENT_QUERY);
            await expect(
              page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(PATIENT_NAME) }),
            ).toBeVisible();
            await page.press('Enter');
            const bookRow = page.getByTestId('menu-row-patient.book');
            await expect(bookRow).toBeVisible();
            await expect(bookRow).not.toHaveClass(/dimmed/);
            await page.press('b');
            await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
            await page.press('n');
            await expect(page.getByTestId('menu-title')).toHaveText('Length');
            await expect(page.locator('[data-testid^="menu-row-"].hi .label')).toHaveText('60 minutes');
            await page.press('Enter');
            await expect(page.getByTestId('menu-title')).toHaveText('Opening');
            const opening = await highlightedOpening(page);
            const cursor = await page.fetchCursor();
            await page.press('Enter');
            const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
            assert.equal(booking.ok, true, booking.responseBody);
            const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
            bookedAppointmentId = booked.appointment_id;
            const visit = await landedVisit(page, bookedAppointmentId, opening);
            assert.equal(visit.appointment_type?.name, NEW_PATIENT_TYPE_NAME);
            assert.deepEqual(visit.procedure_codes, [EXPECTED_CODE]);
            assert.deepEqual(visit.items, []);
            assert.equal(visit.plan_name, PATIENT_PLAN_NAME);

            const card = page.locator(
              `[data-testid="appointment-card"][data-appointment-id="${bookedAppointmentId}"]`,
            );
            await expect(card).toHaveAttribute('aria-pressed', 'true');
            await expect(card.locator('.codes')).toHaveText(EXPECTED_CODE);

            await expect(page.getByTestId('panel-name')).toHaveText(PATIENT_NAME);
            await expect(page.getByTestId('panel-minutes')).toHaveText('60 min');
            await expect(page.getByTestId('panel-chair')).toHaveText(
              `${opening.chair} · ${NEW_PATIENT_TYPE_NAME}`,
            );
            await expect(page.getByTestId('panel-identity')).toHaveText(
              `${PATIENT_CHART_NUMBER} · ${PATIENT_PLAN_NAME}`,
            );

            await page.press('Control+Space');
            await expect(page.getByTestId('menu-title')).toBeVisible();
            await page.press('v');
            await page.press('p');
            await expect(page.getByTestId('provider-column').first()).toBeVisible();
            const placed = await waitForProviderPlacement(bookedAppointmentId);
            assert.deepEqual(placed, [{ provider: PROCEDURE_PROVIDER, codes: EXPECTED_CODE }]);
          } finally {
            if (bookedAppointmentId !== null) {
              const cancelled = await pageJson(
                page,
                `/api/appointments/${encodeURIComponent(bookedAppointmentId)}/cancel`,
                { method: 'POST', body: {} },
              );
              assert.equal(
                cancelled.ok,
                true,
                `failed to cancel booked visit ${bookedAppointmentId}: ${JSON.stringify(cancelled.body)}`,
              );
            }
          }
        },
        () => [],
      ),
  );
});

describe('keyboard-book-from-plan', () => {
  const test = bindKeyboardTests(page);

  const NEW_PATIENT_TYPE_ID = '01JD0000000000000000000054';

  const NEW_PATIENT_TYPE_NAME = 'New patient / exam';

  const EXAM_CODE = 'D0150';

  const EXAM_LABEL = 'Comprehensive oral evaluation - new or established patient';

  const EXTRACTION_CODE = 'DEMO-EXT';

  const PHASE_PATIENT = 'Hana Whitfield';

  const PHASE_QUERY = 'Whitfield';

  const EMPTY_PATIENT = 'Ingrid Solheim';

  const EMPTY_QUERY = 'Solheim';

  const UNLINKED_PATIENT = 'Soren Vale';

  const UNLINKED_QUERY = 'Vale';

  async function apiPost(
    token: string,
    path: string,
    body: unknown,
  ): Promise<{ ok: boolean; status: number; body: unknown }> {
    const response = await page.request(path, {
      method: 'POST',
      headers: {
        cookie: `session=${token}`,
        'content-type': 'application/json',
      },
      body: JSON.stringify(body),
    });
    const text = await response.text();
    return {
      ok: response.ok,
      status: response.status,
      body: text === '' ? null : JSON.parse(text),
    };
  }

  async function apiGet(
    token: string,
    path: string,
  ): Promise<{ ok: boolean; status: number; body: unknown }> {
    const response = await page.request(path, {
      headers: { cookie: `session=${token}` },
    });
    const text = await response.text();
    return {
      ok: response.ok,
      status: response.status,
      body: text === '' ? null : JSON.parse(text),
    };
  }

  async function seedAcceptedPlan(
    patientName: string,
    planned: ReadonlyArray<{ code: string; phase: number; tooth: string }>,
  ): Promise<{ chartId: string; itemIds: string[]; clinicianToken: string }> {
    const clinicianToken = await page.signInAs(DEMO_USERS.clinician);
    const peopleRes = await apiGet(clinicianToken, `/api/people?q=${encodeURIComponent(patientName)}`);
    assert.equal(peopleRes.ok, true);
    const match = (peopleRes.body as Array<{ chart_id: string | null; display_name: string }>).find(
      (person) => person.display_name.startsWith(patientName) && person.chart_id !== null,
    );
    assert.ok(match?.chart_id);
    const chartId = match.chart_id;

    const codesRes = await apiGet(clinicianToken, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
    assert.equal(codesRes.ok, true);
    const catalog = (codesRes.body as ProcedureCodeCatalogPayload).codes;
    const items = planned.map((entry) => {
      const code = catalog.find((candidate) => candidate.code === entry.code);
      assert.ok(code, `missing catalog code ${entry.code}`);
      return {
        procedure_code_id: code.id,
        phase: entry.phase,
        target: {
          numbering_system: 'universal',
          tooth: entry.tooth,
          surfaces: null,
          region_kind: null,
          region: null,
        },
        material: null,
        alloy: null,
      };
    });

    const created = await apiPost(clinicianToken, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'plan_items', items }],
    });
    assert.equal(created.ok, true, JSON.stringify(created.body));

    const summaryRes = await apiGet(clinicianToken, `/api/charts/${encodeURIComponent(chartId)}/summary`);
    assert.equal(summaryRes.ok, true);
    const planItems = (summaryRes.body as ChartSummaryPayload).plan?.items ?? [];
    assert.equal(planItems.length, planned.length);
    const itemIds = planItems.map((item) => item.plan_item_id);

    const accepted = await apiPost(clinicianToken, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      idempotency_key: crypto.randomUUID(),
      commands: itemIds.map((plan_item_id) => ({ command: 'accept_plan_item', plan_item_id })),
    });
    assert.equal(accepted.ok, true, JSON.stringify(accepted.body));
    return { chartId, itemIds, clinicianToken };
  }

  async function findPatientInMenu(query: string, fullName: string): Promise<void> {
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), query);
    await expect(
      page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(fullName) }),
    ).toBeVisible();
    await page.press('Enter');
  }

  it('W11-08: coordinator books accepted phase 1 from the plan with matching appointment type and duration, procedures stay linked, and completing them updates the plan', () =>
    runKeyboardTest(
      page,
      'W11-08: coordinator books accepted phase 1 from the plan with matching appointment type and duration, procedures stay linked, and completing them updates the plan',
      async () => {
        const seeded = await seedAcceptedPlan(PHASE_PATIENT, [
          { code: EXAM_CODE, phase: 1, tooth: '14' },
          { code: EXAM_CODE, phase: 1, tooth: '19' },
          { code: EXTRACTION_CODE, phase: 2, tooth: '32' },
        ]);
        const [exam14Id, exam19Id, extraction32Id] = seeded.itemIds;
        assert.ok(exam14Id && exam19Id && extraction32Id);

        let bookedAppointmentId: string | null = null;
        let bookedEventId: string | null = null;
        const completedCommandIds: string[] = [];

        try {
          await signIn(page);
          const startCursor = await page.fetchCursor();
          await page.startKeyboardOnly();

          await findPatientInMenu(PHASE_QUERY, PHASE_PATIENT);
          const bookPlanRow = page.getByTestId('menu-row-patient.book_plan');
          await expect(bookPlanRow).toBeVisible();
          await expect(bookPlanRow).not.toHaveClass(/dimmed/);
          await page.press('k');

          await expect(page.getByTestId('menu-title')).toHaveText('Phase or item to book');
          assert.deepEqual(
            (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim()),
            [
              'Phase 1 · 2 items',
              'Phase 2 · 1 item',
              `#14 · ${EXAM_CODE} ${EXAM_LABEL}`,
              `#19 · ${EXAM_CODE} ${EXAM_LABEL}`,
              '#32 · DEMO-EXT Extraction',
            ],
          );
          await expect(page.locator('[data-testid^="menu-row-"].hi .label')).toHaveText('Phase 1 · 2 items');

          await page.press('Enter');
          await expect(page.getByTestId('menu-title')).toHaveText('Length');
          await expect(page.locator('[data-testid^="menu-row-"].hi .label')).toHaveText('60 minutes');

          await page.press('Enter');
          await expect(page.getByTestId('menu-title')).toHaveText('Opening');
          const opening = await highlightedOpening(page);
          const postCursor = await page.fetchCursor();
          await page.press('Enter');

          const booking = await waitForFetch(page, postCursor, '/api/appointments', 'POST');
          assert.equal(booking.ok, true, booking.responseBody);
          const sent = JSON.parse(booking.requestBody) as {
            appointment_type_id: string;
            minutes: number;
            plan_item_ids?: string[];
          };
          assert.equal(sent.appointment_type_id, NEW_PATIENT_TYPE_ID);
          assert.equal(sent.minutes, 60);
          assert.deepEqual(sent.plan_item_ids, [exam14Id, exam19Id]);

          const booked = JSON.parse(booking.responseBody) as { appointment_id: string; event_id: string };
          bookedAppointmentId = booked.appointment_id;
          bookedEventId = booked.event_id;

          const visit = await landedVisit(page, bookedAppointmentId, opening);
          const book = await liveBook(page);
          assert.equal(visit.appointment_type?.id, NEW_PATIENT_TYPE_ID);
          assert.equal(visit.appointment_type?.name, NEW_PATIENT_TYPE_NAME);
          assert.equal(visitTimes(visit.starts_local, visit.ends_local, book.timezone).minutes, 60);
          assert.deepEqual(
            visit.items.map((item) => ({
              plan_item_id: item.plan_item_id,
              code: item.code,
              target: item.target,
            })),
            [
              { plan_item_id: exam14Id, code: EXAM_CODE, target: '14' },
              { plan_item_id: exam19Id, code: EXAM_CODE, target: '19' },
            ],
          );

          await expect(page.getByTestId('panel-name')).toHaveText(PHASE_PATIENT);
          await expect(page.getByTestId('panel-minutes')).toHaveText('60 min');
          await expect(page.getByTestId('panel-chair')).toHaveText(`${opening.chair} · ${NEW_PATIENT_TYPE_NAME}`);
          await expect(page.getByTestId('plan-line')).toHaveCount(2);

          const forbidden = (await page.fetchLog()).slice(startCursor).filter((entry) => entry.status === 403);
          assert.deepEqual(forbidden, []);

          await page.endKeyboardOnly();
          await openChartAsClinician(page, PHASE_PATIENT);
          assert.equal(await chartIdOf(page), seeded.chartId);
          await page.startKeyboardOnly();

          for (const tooth of ['14', '19']) {
            await page.press('Space');
            const quickLine = page.getByTestId('quick-line');
            await expect(quickLine).toBeFocused();
            await typeIntoFocused(page, quickLine, `d ${tooth}`);
            await expect(page.getByTestId('quick-line-preview')).toHaveText(`Complete planned ${EXAM_CODE} #${tooth}`);
            await page.press('Enter');
            await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
            const cmdCursor = await page.fetchCursor();
            await page.press('Enter');
            const posted = await waitForFetch(page, cmdCursor, `/api/charts/${seeded.chartId}/commands`, 'POST');
            assert.equal(posted.ok, true, posted.responseBody);
            const result = JSON.parse(posted.responseBody) as { command_id?: string };
            if (result.command_id) completedCommandIds.push(result.command_id);
            await expect(page.getByTestId('chart-toast')).toContainText(`Recorded: Complete planned ${EXAM_CODE} #${tooth}`);
            await page.press('Escape');
            await expect(page.getByTestId('chart-toast')).toHaveCount(0);
          }

          const afterSummaryRes = await pageJson(page, `/api/charts/${encodeURIComponent(seeded.chartId)}/summary`);
          assert.equal(afterSummaryRes.ok, true);
          const afterItems = (afterSummaryRes.body as ChartSummaryPayload).plan?.items ?? [];
          const byId = new Map(afterItems.map((item) => [item.plan_item_id, item]));
          const afterExam14 = byId.get(exam14Id);
          const afterExam19 = byId.get(exam19Id);
          const afterExtraction32 = byId.get(extraction32Id);
          assert.ok(afterExam14 && afterExam19 && afterExtraction32);
          assert.equal(itemState(afterExam14), 'completed');
          assert.notEqual(afterExam14.completed_on, null);
          assert.equal(itemState(afterExam19), 'completed');
          assert.notEqual(afterExam19.completed_on, null);
          assert.equal(itemState(afterExtraction32), 'accepted');
          assert.equal(afterExtraction32.completed_on, null);
          await expect(page.getByTestId('plan-item').nth(0)).toContainText(`Completed ${afterExam14.completed_on}`);
          await expect(page.getByTestId('plan-item').nth(1)).toContainText(`Completed ${afterExam19.completed_on}`);
          await expect(page.getByTestId('plan-item').nth(2)).toContainText('Accepted');

          const bookableAfterRes = await pageJson(
            page,
            `/api/charts/${encodeURIComponent(seeded.chartId)}/bookable-plan-items?office_id=${encodeURIComponent(book.office_id)}`,
          );
          assert.equal(bookableAfterRes.ok, true);
          assert.deepEqual(
            (bookableAfterRes.body as BookablePlanItemPayload[]).map((item) => ({
              plan_item_id: item.plan_item_id,
              phase: item.phase,
              appointment_type_id: item.appointment_type_id,
            })),
            [{ plan_item_id: extraction32Id, phase: 2, appointment_type_id: null }],
          );
        } finally {
          const clinicianToken = await page.signInAs(DEMO_USERS.clinician);
          for (const commandId of [...completedCommandIds].reverse()) {
            const undone = await apiPost(
              clinicianToken,
              `/api/charts/${encodeURIComponent(seeded.chartId)}/commands`,
              {
                idempotency_key: crypto.randomUUID(),
                commands: [{ command: 'undo', undone_command_id: commandId, reason: 'test cleanup' }],
              },
            );
            assert.equal(undone.ok, true, JSON.stringify(undone.body));
          }
          if (bookedAppointmentId !== null && bookedEventId !== null) {
            const fdToken = await page.signInAs(DEMO_USERS.frontDesk);
            const undone = await apiPost(
              fdToken,
              `/api/appointments/${encodeURIComponent(bookedAppointmentId)}/undo`,
              { event_id: bookedEventId },
            );
            assert.equal(undone.ok, true, JSON.stringify(undone.body));
          }
        }
      },
      () => [],
    ),
  );

  test('book from plan refuses with a clear notice when no accepted items exist and falls back to appointment type for an unlinked phase', async () => {
    const seeded = await seedAcceptedPlan(UNLINKED_PATIENT, [
      { code: EXTRACTION_CODE, phase: 1, tooth: '32' },
    ]);
    const [extractionId] = seeded.itemIds;
    assert.ok(extractionId);

    await signIn(page);
    const writeCursor = await page.fetchCursor();
    await page.startKeyboardOnly();

    try {
      await findPatientInMenu(EMPTY_QUERY, EMPTY_PATIENT);
      const emptyCursor = await page.fetchCursor();
      await page.press('k');
      await expect(page.getByTestId('appointment-toast')).toHaveText(NO_ACCEPTED_PLAN_ITEMS);
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      const emptyPosts = (await page.fetchLog())
        .slice(emptyCursor)
        .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/appointments'));
      assert.deepEqual(emptyPosts, []);
      await page.press('Escape');

      await findPatientInMenu(UNLINKED_QUERY, UNLINKED_PATIENT);
      for (let step = 0; step < 4; step += 1) await page.press('Escape');
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      await page.press('Control+Space');
      await expect(page.getByTestId('menu-title')).toBeVisible();
      await page.press('p');
      await expect(page.getByTestId('menu-row-patient.book_plan')).toBeVisible();
      await page.press('k');
      await expect(page.getByTestId('menu-title')).toHaveText('Phase or item to book');
      assert.deepEqual(
        (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim()),
        ['Phase 1 · 1 item', '#32 · DEMO-EXT Extraction'],
      );
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
      await page.press('r');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Length');
      await expect(page.locator('[data-testid^="menu-row-"].hi .label')).toHaveText('60 minutes');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Opening');
      const opening = await highlightedOpening(page);
      const postCursor = await page.fetchCursor();
      await page.press('Enter');

      const booking = await waitForFetch(page, postCursor, '/api/appointments', 'POST');
      assert.equal(booking.ok, true, booking.responseBody);
      const sent = JSON.parse(booking.requestBody) as { minutes: number; plan_item_ids?: string[] };
      assert.equal(sent.minutes, 60);
      assert.deepEqual(sent.plan_item_ids, [extractionId]);

      const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
      const visit = await landedVisit(page, booked.appointment_id, opening);
      assert.equal(visit.appointment_type?.name, 'Restorative');
      assert.deepEqual(
        visit.items.map((item) => item.plan_item_id),
        [extractionId],
      );
      const forbidden = (await page.fetchLog()).slice(writeCursor).filter((entry) => entry.status === 403);
      assert.deepEqual(forbidden, []);
    } finally {
      await undoWrites(page, writeCursor);
    }
  });
});

describe('keyboard-openings', () => {
  const test = bindKeyboardTests(page);

  test('the first opening listed for a patient with another visit that day is accepted and the visit lands there', async () => {
    await signIn(page);
    const visit = await visitNamed(page, 'Owen Mbeki', 'reschedule');
    await page.startKeyboardOnly();
    await selectVisitWithKeys(page, visit);
    await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
    await pressSequence(page, ['Control+Space', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
    const opening = await highlightedOpening(page);
    await page.press('Enter');
    await landedVisit(page, visit.appointment_id, opening);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${visit.patient_name}.`);
  });

  test('rescheduling sends the moved visit id with the openings search', async () => {
    await signIn(page);
    const visit = await visitNamed(page, 'Owen Mbeki', 'reschedule');
    const cursor = await page.fetchCursor();
    await page.startKeyboardOnly();
    await selectVisitWithKeys(page, visit);
    await pressSequence(page, ['Control+Space', 'a', 'm']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
    const request = await waitForFetch(page, cursor, '/api/booking-openings');
    assert.equal(new URL(request.url, 'http://x').searchParams.get('appointment_id'), visit.appointment_id);
  });

  test('a keyboard reschedule lands a visit in a slot overlapping its own time in the same chair', async () => {
    await signIn(page);
    const book = await liveBook(page);
    const visits = book.appointments.filter((visit) => visit.allowed_actions.includes('reschedule') && visit.flow === null);
    await page.startKeyboardOnly();
    for (const visit of visits) {
      const chairIndex = book.operatories.findIndex((chair) => chair.id === visit.operatory_id);
      assert.ok(chairIndex >= 0);
      const chair = book.operatories[chairIndex].name;
      const start = minutesOfDay(book.date, visit.starts_local);
      const end = minutesOfDay(book.date, visit.ends_local);
      await selectVisitWithKeys(page, visit);
      await pressSequence(page, ['Control+Space', 'a', 'm']);
      await expect(page.getByTestId('menu-title')).toHaveText('Opening');
      await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
      const openings = (await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents()).map(parseOpening);
      const index = openings.findIndex((opening) => {
        const candidate = minutesOfDay(book.date, `${opening.date} ${opening.time}:00`);
        return opening.date === book.date && opening.chair === chair && candidate !== start && candidate < end && candidate + end - start > start;
      });
      if (index < 0) {
        await page.press('Escape');
        if (await page.getByTestId('command-menu').count() > 0) await page.press('Escape');
        await expect(page.getByTestId('command-menu')).toHaveCount(0);
        continue;
      }
      const opening = openings[index];
      for (let step = 0; step < index; step += 1) await page.press('ArrowDown');
      assert.deepEqual(await highlightedOpening(page), opening);
      await page.press('Enter');
      const moved = await landedVisit(page, visit.appointment_id, opening);
      assert.equal(moved.operatory_id, visit.operatory_id);
      const from = minutesOfDay(opening.date, `${opening.date} ${opening.time}:00`);
      const column = page.locator(`[data-testid="operatory-column"]:nth-child(${chairIndex + 1} of [data-testid="operatory-column"])`);
      const card = column.getByRole('button', { name: new RegExp(`^${visit.patient_name},`) });
      await expect(card).toBeVisible();
      await expect(card.locator('.time')).toHaveText(cardRange(from, from + end - start));
      return;
    }
    assert.fail('no demo visit has a different listed opening overlapping its own time in the same chair');
  });
});
