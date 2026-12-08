import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach, describe } from 'node:test';
import type { AddCoverageRequest, ChartCommandResult, ChartSummaryPayload, CoverageAddedPayload, DocumentPayload, InsurancePlanPayload, ProcedureCodeCatalogPayload, RecordPredeterminationRequest, RegisteredPatientPayload, RequestPredeterminationRequest } from '../src/lib/api/types.ts';
import { dueDay, monthAndDay } from '../src/lib/chart/labCase.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, highlightedOpening, landedVisit, liveBook, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-predeterminations', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-predetermination-expired', () => {
  const test = bindKeyboardTests(page);

  const CROWN = 'DEMO-CRN';

  const ADULT_BIRTH = '1984-05-19';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const MEMBER_ID = 'MB-8841205';

  const GROUP_NUMBER = 'GRP-4420';

  const EXPIRED_NUMBER = 'PD-EXP-2026';

  type Json<T> = { status: number; body: T };

  type SeededExpiredPatient = {
    patient: RegisteredPatientPayload;
    name: string;
    lastName: string;
    coverageId: string;
    planItemId: string;
    predeterminationId: string;
    today: string;
    expiredOn: string;
  };

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  function digits(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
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

  async function seedExpiredCrownPatient(): Promise<SeededExpiredPatient> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const expiredOn = shiftDate(today, -45);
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
    assert.equal(registered.status, 201);

    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(plan, 'no Delta PPO plan in the demo');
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
    const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(crown, `no ${CROWN} in the demo`);

    const planned = await asUser<ChartCommandResult>(
      clinician,
      `/api/charts/${registered.body.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'plan_items',
              items: [
                {
                  procedure_code_id: crown.id,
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
      clinician,
      `/api/charts/${registered.body.chart_id}/summary`,
    );
    assert.equal(summary.status, 200);
    const planItemId = summary.body.plan?.items[0]?.plan_item_id;
    assert.ok(planItemId);

    const accepted = await asUser<ChartCommandResult>(
      clinician,
      `/api/charts/${registered.body.chart_id}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'accept_plan_item', plan_item_id: planItemId }],
        },
      },
    );
    assert.equal(accepted.status, 200, JSON.stringify(accepted.body));

    const predetBody: RecordPredeterminationRequest = {
      idempotency_key: crypto.randomUUID(),
      coverage_id: added.body.coverage_id,
      plan_item_ids: [planItemId],
      number: EXPIRED_NUMBER,
      approved_cents: 59000,
      expires_on: expiredOn,
    };
    const recorded = await asUser<{ predetermination_id: string }>(
      clinician,
      `/api/patients/${registered.body.patient_id}/predeterminations`,
      { method: 'POST', body: predetBody },
    );
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));

    return {
      patient: registered.body,
      name: `${first} ${last}`,
      lastName: last,
      coverageId: added.body.coverage_id,
      planItemId,
      predeterminationId: recorded.body.predetermination_id,
      today,
      expiredOn,
    };
  }

  async function rowLabels(): Promise<string[]> {
    const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
    return labels.map((label) => label.trim());
  }

  async function rowKeys(): Promise<string[]> {
    const keys = await page.locator('[data-testid^="menu-row-"] .key').allTextContents();
    return keys.map((key) => key.trim());
  }

  function appointmentPostsAfter(log: readonly FetchEntry[], cursor: number): FetchEntry[] {
    return log
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/api\/appointments$/.test(entry.url));
  }

  function predetRequestPostsAfter(
    log: readonly FetchEntry[],
    cursor: number,
  ): Array<{ status: number; body: RequestPredeterminationRequest }> {
    return log
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/predetermination-requests$/.test(entry.url) && entry.done)
      .map((entry) => ({ status: entry.status, body: JSON.parse(entry.requestBody) as RequestPredeterminationRequest }));
  }

  async function pickExpiredCrownViaBookFromPlan(): Promise<void> {
    await expect(page.getByTestId('menu-title')).toHaveText('Phase or item to book');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('Enter');
  }

  test('W7-04: scheduling an accepted item with an expired predetermination flags it as expired before booking, Escape posts nothing, r launches resubmission without booking, and b books anyway', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const seeded = await seedExpiredCrownPatient();
    const expiredTitle = `Predetermination expired ${shortDate(seeded.expiredOn)}`;

    await page.open(`/#chart=${encodeURIComponent(seeded.patient.chart_id)}`);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toContainText(seeded.name);
    await expect(page.getByTestId('plan-card')).toBeVisible();

    const expiredLine = page.locator(
      `[data-testid="plan-footer"] li[data-key="predetermination-${seeded.predeterminationId}"]`,
    );
    await expect(expiredLine).toBeVisible();
    await expect(expiredLine).toHaveText(
      `Predetermination ${EXPIRED_NUMBER} expired ${dueDay(seeded.expiredOn, seeded.today)}`,
    );
    assert.equal(await expiredLine.attribute('data-warning'), 'true');

    await page.startKeyboardOnly();

    const escapeCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'k']);
    await expect(page.getByTestId('daybook-bar')).toBeVisible();
    await pickExpiredCrownViaBookFromPlan();

    await expect(page.getByTestId('menu-title')).toHaveText(expiredTitle);
    assert.deepEqual(await rowLabels(), ['Resubmit predetermination', 'Book anyway']);
    assert.deepEqual(await rowKeys(), ['r', 'b']);
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(appointmentPostsAfter(await page.fetchLog(), escapeCursor), []);

    const resubmitCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'k']);
    await pickExpiredCrownViaBookFromPlan();
    await expect(page.getByTestId('menu-title')).toHaveText(expiredTitle);
    await page.press('r');

    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
    await page.press('1');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
    const narrative = 'Resubmitting expired crown predetermination for tooth 14 prior to scheduling.';
    await typeIntoFocused(page, page.getByTestId('menu-filter'), narrative);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Request predetermination');
    await page.press('y');

    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Requested predetermination from Delta · PPO for ${seeded.name}.`,
    );
    await untilRequestsSettle(page);

    const logAfterResubmit = await page.fetchLog();
    assert.deepEqual(appointmentPostsAfter(logAfterResubmit, resubmitCursor), []);
    const submitted = predetRequestPostsAfter(logAfterResubmit, resubmitCursor);
    assert.equal(submitted.length, 1);
    assert.equal(submitted[0].status, 200);
    assert.deepEqual(submitted[0].body.plan_item_ids, [seeded.planItemId]);
    assert.equal(submitted[0].body.narrative, narrative);

    const summaryAfterResubmit = (
      await pageJson(page, `/api/charts/${encodeURIComponent(seeded.patient.chart_id)}/summary`)
    ).body as ChartSummaryPayload;
    assert.equal(summaryAfterResubmit.predetermination_requests.length, 1);
    assert.deepEqual(summaryAfterResubmit.predetermination_requests[0].plan_item_ids, [seeded.planItemId]);

    await page.endKeyboardOnly();
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), seeded.lastName);
    await expect(
      page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(seeded.name) }),
    ).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
    await page.press('a');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const opening = await highlightedOpening(page);
    await page.press('Enter');

    await expect(page.getByTestId('menu-title')).toHaveText(expiredTitle);
    const bookCursor = await page.fetchCursor();
    try {
      await page.press('b');
      await expect(page.getByTestId('menu-title')).toHaveText('Override reason (at least 10 characters)');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Patient authorized proceeding while renewal is pending.');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Book');
      const overrideCursor = await page.fetchCursor();
      await page.press('y');

      const booking = await waitForFetch(page, overrideCursor, '/api/appointments', 'POST');
      assert.equal(booking.ok, true, booking.responseBody);
      const booked = JSON.parse(booking.responseBody) as { appointment_id: string; event_id: string };
      const sent = JSON.parse(booking.requestBody) as { plan_item_ids?: string[] };
      assert.deepEqual(sent.plan_item_ids, [seeded.planItemId]);

      const visit = await landedVisit(page, booked.appointment_id, opening);
      assert.deepEqual(
        visit.items.map((item) => item.plan_item_id),
        [seeded.planItemId],
      );
      await expect(page.getByTestId('appointment-toast')).toContainText(`Booked ${seeded.name}.`);
    } finally {
      await undoWrites(page, bookCursor);
    }
  });

  test('stock front desk without chart.view sees the expired predetermination prompt and choosing r shows Needs chart.view without booking or sending refused reads', async () => {
    await openDayBook(page, DEMO_USERS.stockFrontDesk);
    const seeded = await seedExpiredCrownPatient();
    const expiredTitle = `Predetermination expired ${shortDate(seeded.expiredOn)}`;

    await page.startKeyboardOnly();
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), seeded.lastName);
    await expect(
      page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(seeded.name) }),
    ).toBeVisible();
    await page.press('Enter');

    await expect(page.getByTestId('menu-row-patient.book_plan')).toBeVisible();
    await page.press('k');
    await pickExpiredCrownViaBookFromPlan();

    await expect(page.getByTestId('menu-title')).toHaveText(expiredTitle);
    const cursor = await page.fetchCursor();
    await page.press('r');

    await expect(page.getByTestId('registration-toast')).toHaveText('Needs chart access.');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);

    const log = await page.fetchLog();
    assert.deepEqual(appointmentPostsAfter(log, cursor), []);
    const refused = log.slice(cursor).filter((entry) => entry.status === 403);
    assert.deepEqual(refused, []);
  });
});

describe('keyboard-predetermination-request', () => {
  const test = bindKeyboardTests(page);

  const RETAINER = 'DEMO-RET';

  const PONTIC = 'DEMO-PON';

  const CROWN = 'DEMO-CRN';

  const ADULT_BIRTH = '1985-06-14';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const MEMBER_ID = 'MB-7782410';

  const GROUP_NUMBER = 'GRP-9012';

  const PNG_BYTES = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
    'base64',
  );

  type PlanSeed = { code: string; tooth: string; phase: number };

  type Json<T> = { status: number; body: T };

  type SeededPatient = {
    patient: RegisteredPatientPayload;
    name: string;
    coverageId: string | null;
    today: string;
  };

  const BRIDGE_PLAN: PlanSeed[] = [
    { code: RETAINER, tooth: '12', phase: 1 },
    { code: PONTIC, tooth: '13', phase: 1 },
    { code: CROWN, tooth: '14', phase: 1 },
  ];

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  function digits(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
    return text;
  }

  function shareDirectory(): string {
    const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
    assert.ok(directory, 'the runner gives each worker a demo share directory');
    return directory;
  }

  let fileSerial = 0;

  function placeFile(chartId: string, kind: string): string {
    fileSerial += 1;
    const name = `${kind}-${process.pid}-${fileSerial}.png`;
    mkdirSync(join(shareDirectory(), chartId), { recursive: true });
    writeFileSync(join(shareDirectory(), chartId, name), PNG_BYTES);
    return name;
  }

  function removeFile(chartId: string, name: string): void {
    rmSync(join(shareDirectory(), chartId, name), { force: true });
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

  async function seedPatient(options: { withCoverage: boolean; plan: PlanSeed[] }): Promise<SeededPatient> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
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
    assert.equal(registered.status, 201);
    let coverageId: string | null = null;
    if (options.withCoverage) {
      const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
      const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
      assert.ok(plan, 'no Delta PPO plan in the demo');
      const coverage: AddCoverageRequest = {
        idempotency_key: crypto.randomUUID(),
        insurance_plan_id: plan.insurance_plan_id,
        subscriber_person_id: registered.body.person_id,
        subscriber_relationship: 'self',
        member_id: MEMBER_ID,
        group_number: GROUP_NUMBER,
        ordinal: 'primary',
        effective_from: shiftDate(today, -30),
      };
      const added = await asUser<CoverageAddedPayload>(
        frontDesk,
        `/api/patients/${registered.body.patient_id}/coverage`,
        { method: 'POST', body: coverage },
      );
      assert.equal(added.status, 200, JSON.stringify(added.body));
      coverageId = added.body.coverage_id;
    }
    if (options.plan.length > 0) {
      const catalog = await asUser<ProcedureCodeCatalogPayload>(
        clinician,
        `/api/charts/${registered.body.chart_id}/procedure-codes`,
      );
      const items = options.plan.map((seed) => {
        const code = catalog.body.codes.find((entry) => entry.code === seed.code);
        assert.ok(code, `no ${seed.code} in the demo`);
        return {
          procedure_code_id: code.id,
          phase: seed.phase,
          target: { numbering_system: 'universal', tooth: seed.tooth, surfaces: null, region_kind: null, region: null },
          material: null,
          alloy: null,
        };
      });
      const planned = await asUser<ChartCommandResult>(
        clinician,
        `/api/charts/${registered.body.chart_id}/commands`,
        {
          method: 'POST',
          body: { idempotency_key: crypto.randomUUID(), commands: [{ command: 'plan_items', items }] },
        },
      );
      assert.equal(planned.status, 200, JSON.stringify(planned.body));
    }
    return { patient: registered.body, name: `${first} ${last}`, coverageId, today };
  }

  async function registerDocument(
    clinician: string,
    chartId: string,
    name: string,
    fields: { kind: string; teeth: string[]; acquired_on?: string },
  ): Promise<void> {
    const posted = await asUser<ChartCommandResult>(clinician, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'register_document',
            relative_path: `${chartId}/${name}`,
            kind: fields.kind,
            teeth: fields.teeth,
            procedure_id: null,
            provider_id: DENTIST_ID,
            acquired_on: fields.acquired_on ?? null,
          },
        ],
      },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
  }

  async function openChartFor(chartId: string, name: string): Promise<void> {
    await page.open(`/#chart=${encodeURIComponent(chartId)}`);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toContainText(name);
    await expect(page.getByTestId('plan-card')).toBeVisible();
  }

  async function rowLabels(): Promise<string[]> {
    const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
    return labels.map((label) => label.trim());
  }

  function postedRequests(log: readonly FetchEntry[], cursor: number): Array<{ status: number; body: RequestPredeterminationRequest }> {
    return log
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/predetermination-requests$/.test(entry.url) && entry.done)
      .map((entry) => ({ status: entry.status, body: JSON.parse(entry.requestBody) as RequestPredeterminationRequest }));
  }

  function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
    return log
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/'))
      .map((entry) => `${entry.method} ${entry.url}`);
  }

  test('W7-01: treatment coordinator creates a predetermination request with radiograph and narrative by keys and PlanCard shows awaiting predetermination without reload', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const seeded = await seedPatient({ withCoverage: true, plan: BRIDGE_PLAN });
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const radiographName = placeFile(seeded.patient.chart_id, 'radiograph');
    const photoName = placeFile(seeded.patient.chart_id, 'photo');
    try {
      await registerDocument(clinician, seeded.patient.chart_id, radiographName, {
        kind: 'radiograph',
        teeth: ['12', '13', '14'],
        acquired_on: seeded.today,
      });
      await registerDocument(clinician, seeded.patient.chart_id, photoName, {
        kind: 'photo',
        teeth: ['14'],
      });
      const docs = await asUser<DocumentPayload[]>(clinician, `/api/charts/${seeded.patient.chart_id}/documents`);
      assert.equal(docs.status, 200);
      assert.equal(docs.body.length, 2);
      const photoDoc = docs.body[0];
      const radiographDoc = docs.body[1];
      assert.equal(photoDoc.kind, 'photo');
      assert.equal(radiographDoc.kind, 'radiograph');

      const beforeSummary = (await pageJson(page, `/api/charts/${seeded.patient.chart_id}/summary`))
        .body as ChartSummaryPayload;
      const planItemIds = (beforeSummary.plan?.items ?? []).map((item) => item.plan_item_id);
      assert.equal(planItemIds.length, 3);

      await openChartFor(seeded.patient.chart_id, seeded.name);
      await page.startKeyboardOnly();

      const cursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'q']);
      await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
      assert.deepEqual(await rowLabels(), [`Delta · PPO · primary · ${MEMBER_ID}`]);
      await page.press('1');

      await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
      await page.press('1');
      await page.press('2');
      await page.press('3');
      await page.press('Enter');

      await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
      assert.deepEqual(await rowLabels(), [
        'No attachment',
        'Photo · #14 · no date',
        `Radiograph · #12 #13 #14 · ${monthAndDay(seeded.today)}`,
      ]);
      await expect(page.locator('#menu-rows .row.hi .label')).toHaveText('No attachment');
      await page.press('2');
      await page.press('Enter');

      await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
      const input = page.getByTestId('menu-filter');
      await expect(input).toBeVisible();
      const narrative = 'Three-unit bridge replacing missing tooth 13 with recurrent decay on abutments 12 and 14.';
      await typeIntoFocused(page, input, narrative);
      await page.press('Enter');

      await expect(page.getByTestId('menu-title')).toHaveText('Request predetermination');
      await expect(page.getByTestId('menu-row-confirm')).toContainText(
        `Request predetermination from Delta · PPO for ${seeded.name}: 3 items, $3480.00, 1 attachment?`,
      );
      await page.press('y');

      await expect(page.getByTestId('registration-toast')).toHaveText(
        `Requested predetermination from Delta · PPO for ${seeded.name}.`,
      );
      const cardRow = page.getByTestId('plan-predet-request');
      await expect(cardRow).toBeVisible();
      await expect(cardRow).toHaveText(
        `Awaiting predetermination · Delta PPO · $3480.00 · Sent ${dueDay(seeded.today, seeded.today)} · 1 attachment · 0 days`,
      );
      await untilRequestsSettle(page);

      const posts = postedRequests(await page.fetchLog(), cursor);
      assert.equal(posts.length, 1);
      assert.equal(posts[0].status, 200);
      assert.deepEqual(
        { ...posts[0].body, idempotency_key: '' },
        {
          idempotency_key: '',
          coverage_id: seeded.coverageId,
          plan_item_ids: planItemIds,
          document_ids: [radiographDoc.id],
          narrative,
        },
      );

      const afterSummary = (await pageJson(page, `/api/charts/${seeded.patient.chart_id}/summary`))
        .body as ChartSummaryPayload;
      assert.equal(afterSummary.predetermination_requests.length, 1);
      assert.deepEqual(
        { ...afterSummary.predetermination_requests[0], id: '' },
        {
          id: '',
          carrier: 'Delta',
          plan_name: 'PPO',
          sent_on: seeded.today,
          submitted_cents: 348000,
          days_outstanding: 0,
          plan_item_ids: planItemIds,
          document_count: 1,
        },
      );
    } finally {
      removeFile(seeded.patient.chart_id, radiographName);
      removeFile(seeded.patient.chart_id, photoName);
    }
  });

  test('blank narrative refuses, Escape at confirm posts nothing, Enter on Attachments with nothing marked posts empty document_ids, and out-of-order marking posts list order', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const seeded = await seedPatient({ withCoverage: true, plan: BRIDGE_PLAN.slice(0, 2) });
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const radiographName = placeFile(seeded.patient.chart_id, 'radiograph');
    const photoName = placeFile(seeded.patient.chart_id, 'photo');
    try {
      await registerDocument(clinician, seeded.patient.chart_id, radiographName, {
        kind: 'radiograph',
        teeth: ['12'],
        acquired_on: seeded.today,
      });
      await registerDocument(clinician, seeded.patient.chart_id, photoName, {
        kind: 'photo',
        teeth: ['13'],
      });
      const docs = await asUser<DocumentPayload[]>(clinician, `/api/charts/${seeded.patient.chart_id}/documents`);
      assert.equal(docs.status, 200);
      const listOrderIds = docs.body.map((doc) => doc.id);
      assert.equal(listOrderIds.length, 2);

      await openChartFor(seeded.patient.chart_id, seeded.name);
      await page.startKeyboardOnly();

      const blankCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'q']);
      await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
      await page.press('1');
      await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
      await page.press('1');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
      await page.press('Enter');
      await expect(page.getByTestId('registration-toast')).toHaveText('A clinical narrative is required.');
      await untilRequestsSettle(page);
      assert.deepEqual(postedRequests(await page.fetchLog(), blankCursor), []);

      const escapeCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'q']);
      await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
      await page.press('1');
      await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
      await page.press('1');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Fractured retainer abutment.');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Request predetermination');
      await page.press('Escape');
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      await untilRequestsSettle(page);
      assert.deepEqual(postedRequests(await page.fetchLog(), escapeCursor), []);

      const noAttachCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'q']);
      await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
      await page.press('1');
      await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
      await page.press('1');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
      await expect(page.locator('#menu-rows .row.hi .label')).toHaveText('No attachment');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Retainer needed without radiograph.');
      await page.press('Enter');
      await expect(page.getByTestId('menu-row-confirm')).toContainText('1 item, $1050.00, 0 attachments?');
      await page.press('Enter');
      await expect(page.getByTestId('plan-predet-request')).toHaveCount(1);
      await expect(page.getByTestId('plan-predet-request')).toHaveText(
        `Awaiting predetermination · Delta PPO · $1050.00 · Sent ${dueDay(seeded.today, seeded.today)} · 0 days`,
      );
      await untilRequestsSettle(page);
      const firstPosts = postedRequests(await page.fetchLog(), noAttachCursor);
      assert.equal(firstPosts.length, 1);
      assert.deepEqual(firstPosts[0].body.document_ids, []);

      const twoDocsCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'q']);
      await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
      await page.press('1');
      await expect(page.getByTestId('menu-title')).toHaveText('Items to request');
      await page.press('2');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
      await page.press('2');
      await page.press('1');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Clinical narrative');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Pontic with full documentation.');
      await page.press('Enter');
      await expect(page.getByTestId('menu-row-confirm')).toContainText('1 item, $980.00, 2 attachments?');
      await page.press('y');
      await expect(page.getByTestId('plan-predet-request')).toHaveCount(2);
      await expect(page.getByTestId('plan-predet-request').first()).toHaveText(
        `Awaiting predetermination · Delta PPO · $980.00 · Sent ${dueDay(seeded.today, seeded.today)} · 2 attachments · 0 days`,
      );
      await untilRequestsSettle(page);
      const secondPosts = postedRequests(await page.fetchLog(), twoDocsCursor);
      assert.equal(secondPosts.length, 1);
      assert.deepEqual(secondPosts[0].body.document_ids, listOrderIds);
    } finally {
      removeFile(seeded.patient.chart_id, radiographName);
      removeFile(seeded.patient.chart_id, photoName);
    }
  });

  test('refuses cleanly without active coverage or open priced plan items and dims without patient.edit or chart.view', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const noCov = await seedPatient({ withCoverage: false, plan: BRIDGE_PLAN.slice(0, 1) });
    const noPlan = await seedPatient({ withCoverage: true, plan: [] });

    await openChartFor(noCov.patient.chart_id, noCov.name);
    await page.startKeyboardOnly();
    const noCovCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'q']);
    await expect(page.getByTestId('registration-toast')).toHaveText('No insurance coverage on file.');
    await untilRequestsSettle(page);
    assert.deepEqual(postedRequests(await page.fetchLog(), noCovCursor), []);

    await page.endKeyboardOnly();
    await openChartFor(noPlan.patient.chart_id, noPlan.name);
    await page.startKeyboardOnly();
    const noPlanCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'q']);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      'No priced plan items to request predetermination for.',
    );
    await untilRequestsSettle(page);
    assert.deepEqual(postedRequests(await page.fetchLog(), noPlanCursor), []);

    await page.endKeyboardOnly();
    await page.reset();
    await openDayBook(page, DEMO_USERS.hygienist);
    await openChartFor(noPlan.patient.chart_id, noPlan.name);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'p']);
    const hygRow = page.getByTestId('menu-row-patient.predetermination_request');
    await expect(hygRow).toBeVisible();
    await expect(hygRow).toHaveClass(/dimmed/);
    await expect(hygRow).toContainText('Needs patient editing access');
    const hygCursor = await page.fetchCursor();
    await page.press('q');
    await untilRequestsSettle(page);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText(
      'Needs patient editing access',
    );
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), hygCursor), []);

    await page.endKeyboardOnly();
    await page.reset();
    await openDayBook(page, DEMO_USERS.stockFrontDesk);
    await page.open(`/#patient=${encodeURIComponent(noPlan.patient.patient_id)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', noPlan.patient.patient_id);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'p']);
    const fdRow = page.getByTestId('menu-row-patient.predetermination_request');
    await expect(fdRow).toBeVisible();
    await expect(fdRow).toHaveClass(/dimmed/);
    await expect(fdRow).toContainText('Needs chart access');
    const fdCursor = await page.fetchCursor();
    await page.press('q');
    await untilRequestsSettle(page);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText('Needs chart access');
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), fdCursor), []);
  });
});
