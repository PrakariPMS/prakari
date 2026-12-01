import assert from 'node:assert/strict';
import { after, beforeEach, describe } from 'node:test';
import type {
  AddCoverageRequest,
  ChartCommandResult,
  ChartSummaryPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  ProcedureCodeCatalogPayload,
  RecordPredeterminationRequest,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { dueDay } from '../src/lib/chart/labCase.ts';
import { formatCents } from '../src/lib/menu/ledger.ts';
import { defaultExpiryDate } from '../src/lib/menu/predetermination.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';

const page = new Browser('prakari-keyboard-predetermination-lifecycle', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-predetermination-lifecycle', () => {
  const test = bindKeyboardTests(page);

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
  const ADULT_BIRTH = '1983-06-14';
  const MEMBER_ID = 'MB-7722109';
  const GROUP_NUMBER = 'GRP-8810';

  type Json<T> = { status: number; body: T };

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) {
      text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    }
    return text[0].toUpperCase() + text.slice(1);
  }

  function digits(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) {
      text += String(Math.floor(Math.random() * 10));
    }
    return text;
  }

  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function createInsuredPatient(officeId: string, today: string): Promise<{
    patient: RegisteredPatientPayload;
    name: string;
    lastName: string;
    coverageId: string;
    frontDesk: string;
    clinician: string;
    codes: Map<string, string>;
  }> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const first = letters(7);
    const last = letters(8);
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: officeId,
        person: { first_name: first, last_name: last, birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));

    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(plan, 'no Delta PPO plan in demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: MEMBER_ID,
      group_number: GROUP_NUMBER,
      ordinal: 'primary',
      effective_from: shiftDate(today, -365),
    };
    const added = await asUser<CoverageAddedPayload>(
      frontDesk,
      `/api/patients/${registered.body.patient_id}/coverage`,
      { method: 'POST', body: coverage },
    );
    assert.equal(added.status, 200, JSON.stringify(added.body));

    const catalog = await asUser<ProcedureCodeCatalogPayload>(
      clinician,
      `/api/charts/${registered.body.chart_id}/procedure-codes`,
    );
    assert.equal(catalog.status, 200);
    const codes = new Map(catalog.body.codes.map((entry) => [entry.code, entry.id]));
    return {
      patient: registered.body,
      name: `${first} ${last}`,
      lastName: last,
      coverageId: added.body.coverage_id,
      frontDesk,
      clinician,
      codes,
    };
  }

  function succeededAppointmentPosts(log: readonly FetchEntry[], cursor: number): FetchEntry[] {
    return log
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/api\/appointments$/.test(entry.url) && entry.done && entry.status === 200);
  }

  test('W7-02: recording a structured predetermination response captures per-item amounts, patient portion, reduction reason, and default 12-month expiry on PlanCard', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const seeded = await createInsuredPatient(officeId, today);
    const retainerId = seeded.codes.get('DEMO-RET');
    const ponticId = seeded.codes.get('DEMO-PON');
    assert.ok(retainerId && ponticId);

    const planned = await asUser<ChartCommandResult>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'plan_items',
              items: [
                {
                  procedure_code_id: retainerId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '12', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
                {
                  procedure_code_id: ponticId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '13', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
                {
                  procedure_code_id: retainerId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
              ],
            },
          ],
        },
      },
    );
    assert.equal(planned.status, 200, JSON.stringify(planned.body));

    const summary = await asUser<ChartSummaryPayload>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/summary`,
    );
    assert.equal(summary.status, 200);
    const items = summary.body.plan?.items ?? [];
    assert.equal(items.length, 3);
    const item12 = items.find((item) => item.target === '12');
    const item13 = items.find((item) => item.target === '13');
    const item14 = items.find((item) => item.target === '14');
    assert.ok(item12 && item13 && item14);

    const reqRes = await asUser<{ request_id: string }>(
      seeded.frontDesk,
      `/api/patients/${seeded.patient.patient_id}/predetermination-requests`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          coverage_id: seeded.coverageId,
          plan_item_ids: [item12.plan_item_id, item13.plan_item_id, item14.plan_item_id],
          document_ids: [],
          narrative: 'Three-unit fixed bridge replacing missing tooth 13.',
        },
      },
    );
    assert.equal(reqRes.status, 200, JSON.stringify(reqRes.body));

    const ref12 = item12.estimate?.insurer_cents ?? item12.fee_cents ?? 105000;
    const ref13 = item13.estimate?.insurer_cents ?? item13.fee_cents ?? 98000;
    const ref14 = item14.estimate?.insurer_cents ?? item14.fee_cents ?? 105000;
    const app12 = ref12;
    const pat12 = Math.max(0, (item12.fee_cents ?? 105000) - app12);
    const app13 = Math.max(0, ref13 - 20000);
    const pat13 = Math.max(0, (item13.fee_cents ?? 98000) - app13);
    const app14 = ref14;
    const pat14 = Math.max(0, (item14.fee_cents ?? 105000) - app14);
    const totalApproved = app12 + app13 + app14;
    const totalPatient = pat12 + pat13 + pat14;
    const expectedExpiry = defaultExpiryDate(today);
    const reductionReason = '50% coinsurance on pontic';

    await page.open(`/#chart=${encodeURIComponent(seeded.patient.chart_id)}`);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('plan-card')).toBeVisible();
    await page.startKeyboardOnly();

    const recordCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'e']);
    await expect(page.getByTestId('menu-title')).toHaveText('Predetermination request');
    await page.press('1');

    const input = page.getByTestId('menu-filter');
    await expect(page.getByTestId('menu-title')).toHaveText('Predetermination number');
    await typeIntoFocused(page, input, 'PD-BRIDGE-2026');
    await page.press('Enter');

    const dollarsInput = (cents: number) => (cents / 100).toFixed(2);
    for (const entry of [
      { tooth: '#12', app: app12, pat: pat12, co: '80', reason: null },
      { tooth: '#13', app: app13, pat: pat13, co: '50', reason: reductionReason },
      { tooth: '#14', app: app14, pat: pat14, co: '80', reason: null },
    ]) {
      await expect(page.getByTestId('menu-title')).toContainText(`Approved amount · ${entry.tooth}`);
      await typeIntoFocused(page, input, dollarsInput(entry.app));
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toContainText(`Patient portion · ${entry.tooth}`);
      await typeIntoFocused(page, input, dollarsInput(entry.pat));
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toContainText(`Coinsurance % · ${entry.tooth}`);
      await typeIntoFocused(page, input, entry.co);
      await page.press('Enter');
      if (entry.reason !== null) {
        await expect(page.getByTestId('menu-title')).toContainText(`Reduction reason · ${entry.tooth}`);
        await typeIntoFocused(page, input, entry.reason);
        await page.press('Enter');
      }
    }

    await expect(page.getByTestId('menu-title')).toHaveText('Expires on');
    await page.press('Enter');

    await expect(page.getByTestId('menu-title')).toHaveText('Record predetermination');
    await page.press('y');

    const posted = await waitForFetch(
      page,
      recordCursor,
      `/api/patients/${seeded.patient.patient_id}/predeterminations`,
      'POST',
    );
    assert.equal(posted.status, 200);
    const sentBody = JSON.parse(posted.requestBody) as RecordPredeterminationRequest;
    assert.equal(sentBody.expires_on, expectedExpiry);
    assert.equal(sentBody.approved_cents, totalApproved);
    assert.equal(sentBody.patient_portion_cents, totalPatient);
    assert.equal(sentBody.items?.length, 3);
    assert.equal(sentBody.items?.[1]?.reduction_reason, reductionReason);

    await untilRequestsSettle(page);
    await expect(page.getByTestId('plan-card')).toContainText(
      `Predetermination PD-BRIDGE-2026 · 3 items · Approved ${formatCents(totalApproved)} · Patient ${formatCents(totalPatient)} · exp ${dueDay(expectedExpiry, today)}`,
    );
    const reducedNote = page.locator('[data-testid="plan-item-predet"][data-reduced="true"]');
    await expect(reducedNote).toHaveCount(1);
    await expect(reducedNote).toContainText(`Approved ${formatCents(app13)}`);
    await expect(reducedNote).toContainText(`Patient ${formatCents(pat13)}`);
    await expect(reducedNote).toContainText(`Reduced · ${reductionReason}`);
  });

  test('W7-03: converting an approved predetermination to a claim links the reference and warns on code, tooth, and fee mismatches', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const yesterday = shiftDate(today, -1);
    const seeded = await createInsuredPatient(officeId, today);
    const crownId = seeded.codes.get('DEMO-CRN');
    const buildupId = seeded.codes.get('DEMO-BLD');
    assert.ok(crownId && buildupId);

    const planned = await asUser<ChartCommandResult>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'plan_items',
              items: [
                {
                  procedure_code_id: crownId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '12', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
                {
                  procedure_code_id: crownId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
              ],
            },
          ],
        },
      },
    );
    assert.equal(planned.status, 200, JSON.stringify(planned.body));

    const summary = await asUser<ChartSummaryPayload>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/summary`,
    );
    const itemMatch = summary.body.plan?.items.find((item) => item.target === '12');
    const itemMismatch = summary.body.plan?.items.find((item) => item.target === '14');
    assert.ok(itemMatch && itemMismatch);

    const expiresOn = defaultExpiryDate(today);
    for (const [number, planItemId] of [
      ['PD-MATCH-2026', itemMatch.plan_item_id],
      ['PD-MISMATCH-2026', itemMismatch.plan_item_id],
    ] as const) {
      const rec = await asUser<{ predetermination_id: string }>(
        seeded.frontDesk,
        `/api/patients/${seeded.patient.patient_id}/predeterminations`,
        {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            coverage_id: seeded.coverageId,
            plan_item_ids: [planItemId],
            number,
            approved_cents: 59000,
            expires_on: expiresOn,
          },
        },
      );
      assert.equal(rec.status, 200, JSON.stringify(rec.body));
    }

    for (const completion of [
      { codeId: crownId, tooth: '12', planItemId: itemMatch.plan_item_id, serviceDate: yesterday },
      { codeId: buildupId, tooth: '15', planItemId: itemMismatch.plan_item_id, serviceDate: today },
    ]) {
      const done = await asUser<ChartCommandResult>(
        seeded.clinician,
        `/api/charts/${seeded.patient.chart_id}/commands`,
        {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            commands: [
              {
                command: 'complete_procedure',
                input: {
                  chart_id: seeded.patient.chart_id,
                  procedure_code_id: completion.codeId,
                  service_date: completion.serviceDate,
                  provider_id: DENTIST_ID,
                  office_id: officeId,
                  target: {
                    numbering_system: 'universal',
                    tooth: completion.tooth,
                    surfaces: null,
                    region_kind: null,
                    region: null,
                  },
                  plan_item_id: completion.planItemId,
                  material: null,
                  alloy: null,
                },
              },
            ],
          },
        },
      );
      assert.equal(done.status, 200, JSON.stringify(done.body));
    }

    await page.open(`/#patient=${encodeURIComponent(seeded.patient.patient_id)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', seeded.patient.patient_id);
    await page.startKeyboardOnly();

    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('claims-card')).toBeVisible();

    const firstClaimCursor = await page.fetchCursor();
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
    await page.press('Enter');

    const firstClaim = await waitForFetch(
      page,
      firstClaimCursor,
      `/api/patients/${seeded.patient.patient_id}/claims`,
      'POST',
    );
    assert.equal(firstClaim.status, 200);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('claim-predetermination')).toContainText('Predetermination #PD-MATCH-2026');
    await expect(page.getByTestId('claim-predet-warning')).toHaveCount(0);

    const secondClaimCursor = await page.fetchCursor();
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
    await page.press('Enter');

    const secondClaim = await waitForFetch(
      page,
      secondClaimCursor,
      `/api/patients/${seeded.patient.patient_id}/claims`,
      'POST',
    );
    assert.equal(secondClaim.status, 200);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('registration-toast')).toContainText('PD-MISMATCH-2026');
    await expect(page.getByTestId('claim-predetermination')).toContainText('Predetermination #PD-MISMATCH-2026');
    const warnings = page.getByTestId('claim-predet-warning');
    await expect(warnings).toHaveCount(3);
    const warningTexts = await warnings.allTextContents();
    const joined = warningTexts.join(' | ');
    assert.ok(joined.includes('DEMO-BLD') && joined.includes('DEMO-CRN'), joined);
    assert.ok(joined.includes('#15') && joined.includes('#14'), joined);
    assert.ok(joined.includes('$350.00') && joined.includes('$1,450.00'), joined);
  });

  test('W7-05: booking a large unapproved case blocks a coordinator, lets a manager override with a reason (Escape cancels), and lists the exception with chart jump', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const seeded = await createInsuredPatient(officeId, today);
    const crownId = seeded.codes.get('DEMO-CRN');
    assert.ok(crownId);

    const planned = await asUser<ChartCommandResult>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'plan_items',
              items: [
                {
                  procedure_code_id: crownId,
                  phase: 1,
                  target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
                  material: null,
                  alloy: null,
                },
              ],
            },
          ],
        },
      },
    );
    assert.equal(planned.status, 200, JSON.stringify(planned.body));

    const summary = await asUser<ChartSummaryPayload>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/summary`,
    );
    const planItemId = summary.body.plan?.items[0]?.plan_item_id;
    assert.ok(planItemId);
    const accepted = await asUser<ChartCommandResult>(
      seeded.clinician,
      `/api/charts/${seeded.patient.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'accept_plan_item', plan_item_id: planItemId }],
        },
      },
    );
    assert.equal(accepted.status, 200, JSON.stringify(accepted.body));

    async function runBookFromPlan(): Promise<void> {
      await pressSequence(page, ['Control+Space', 'p', 'k']);
      await expect(page.getByTestId('menu-title')).toHaveText('Phase or item to book');
      await page.press('1');
      await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
      await page.press('c');
      await expect(page.getByTestId('menu-title')).toHaveText('Length');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Opening');
      await page.press('Enter');
    }

    await page.open(`/#chart=${encodeURIComponent(seeded.patient.chart_id)}`);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await page.startKeyboardOnly();

    const tcCursor = await page.fetchCursor();
    await runBookFromPlan();
    await expect(page.getByTestId('appointment-toast')).toContainText(
      "Planned treatment ($1,450.00) exceeds the practice's $500.00 predetermination rule. A manager override with a reason is required.",
    );
    await untilRequestsSettle(page);
    assert.deepEqual(succeededAppointmentPosts(await page.fetchLog(), tcCursor), []);

    await page.endKeyboardOnly();
    await page.reset();
    await openDayBook(page, DEMO_USERS.manager);
    await page.open(`/#patient=${encodeURIComponent(seeded.patient.patient_id)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', seeded.patient.patient_id);
    await page.startKeyboardOnly();

    const cancelCursor = await page.fetchCursor();
    await runBookFromPlan();
    const input = page.getByTestId('menu-filter');
    await expect(page.getByTestId('menu-title')).toHaveText('Override reason (at least 10 characters)');
    await typeIntoFocused(page, input, 'short');
    await page.press('Enter');
    await expect(page.getByTestId('menu-note')).toContainText('Enter at least 10 characters');

    const overrideReason = 'Patient signed cash deposit waiver before insurance approval';
    await typeIntoFocused(page, input, overrideReason);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Book');
    await expect(page.locator('[data-testid^="menu-row-"]').first()).toContainText(
      `Book without predetermination for ${seeded.name}? Reason: ${overrideReason}`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(succeededAppointmentPosts(await page.fetchLog(), cancelCursor), []);

    const bookCursor = await page.fetchCursor();
    try {
      await runBookFromPlan();
      await expect(page.getByTestId('menu-title')).toHaveText('Override reason (at least 10 characters)');
      await typeIntoFocused(page, input, overrideReason);
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Book');
      const overrideCursor = await page.fetchCursor();
      await page.press('y');

      const booked = await waitForFetch(page, overrideCursor, '/api/appointments', 'POST');
      assert.equal(booked.status, 200);
      await untilRequestsSettle(page);

      const reportCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 't', 'q']);
      await expect(page.getByTestId('report-card')).toBeVisible();
      await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'predeterminations');
      await waitForFetch(page, reportCursor, '/api/reports/predeterminations');

      const excCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('g');
      await expect(page.getByTestId('menu-title')).toHaveText('Group by');
      await page.press('e');
      const excFetch = await waitForFetch(page, excCursor, '/api/reports/predeterminations');
      assert.equal(excFetch.status, 200);
      assert.equal(new URL(excFetch.url, 'http://localhost').searchParams.get('group_by'), 'exceptions');

      const row = page.locator('[data-testid="report-row"]').first();
      await expect(row).toBeVisible();
      await expect(row).toContainText(seeded.lastName);
      await expect(row).toContainText(formatCents(145000));
      await expect(row).toContainText(formatCents(50000));
      await expect(row).toContainText(overrideReason);
      await expect(row).toContainText(shortDate(today));

      let foundRow = false;
      for (let step = 0; step < 10; step += 1) {
        const highlightedText = (await page.locator('[data-testid="report-row"][data-highlighted="true"]').allTextContents())[0];
        if (highlightedText?.includes(seeded.lastName)) {
          foundRow = true;
          break;
        }
        await page.press('j');
      }
      assert.equal(foundRow, true);
      await page.press('o');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', seeded.patient.patient_id);
    } finally {
      await undoWrites(page, bookCursor);
    }
  });
});
