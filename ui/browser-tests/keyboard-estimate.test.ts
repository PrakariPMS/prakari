import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ChartEstimatePayload,
  InsurancePlanPayload,
  OfficePayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { ESTIMATE_DISCLAIMER, NO_ESTIMATE_ITEMS } from '../src/lib/menu/estimate.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { DENTIST_ID, chartIdNamed, delay, openChartAsClinician, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { waitDeadline } from './deadline.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { dollars, ledgerKit } from './ledger.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { internalError } from './stubs.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';

const page = new Browser('prakari-keyboard-estimate', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, requested } = ledgerKit(page);

const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const MARISOL = 'Marisol Vega';
const EMPTY_PATIENT = 'Theo Lindqvist';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const CHART_VIEW_REFUSAL =
  'Needs chart access. Dental assistant, Dentist, Expanded-function hygienist or EFDA, Hygienist or Owner can do this.';

const PRINT_PROBE = underPrintRules(`(() => {
  const shellRoot = document.querySelector('.app-shell');
  const card = document.querySelector('[data-testid="estimate-card"]');
  const shown = (selector) => {
    const node = card.querySelector(selector);
    return node !== null && getComputedStyle(node).display !== 'none';
  };
  return {
    others: Array.from(shellRoot.children).filter((child) => child !== card).map((child) => getComputedStyle(child).display),
    card: getComputedStyle(card).display === 'none' ? 'hidden' : 'visible',
    table: shown('[data-testid="estimate-table"]'),
    disclaimer: shown('[data-testid="estimate-disclaimer"]'),
    scrim: shown('.scrim'),
    close: shown('.close'),
    keys: shown('.keys'),
  };
})()`);

type PrintProbe = {
  others: string[];
  card: string;
  table: boolean;
  disclaimer: boolean;
  scrim: boolean;
  close: boolean;
  keys: boolean;
};

type SeededPpoPatient = {
  today: string;
  firstName: string;
  fullName: string;
  patientId: string;
  chartId: string;
  memberId: string;
};

function letters(length: number): string {
  const alphabet = 'abcdefghijklmnopqrstuvwxyz';
  let text = '';
  for (let index = 0; index < length; index += 1) text += alphabet[Math.floor(Math.random() * alphabet.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function randomPhone(): string {
  let tail = '';
  for (let index = 0; index < 4; index += 1) tail += String(Math.floor(Math.random() * 10));
  return `555019${tail}`;
}

type SeedOptions = { planName?: string; priorCrowns?: Array<{ tooth: string; daysAgo: number }> };

async function seedPpoPatient(
  memberId: string,
  planItems: Array<{ code: string; tooth: string; phase: number }> = [],
  options: SeedOptions = {},
): Promise<SeededPpoPatient> {
  const { planName = 'PPO 50', priorCrowns = [] } = options;
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const firstName = letters(9);
  const lastName = letters(8);
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: { first_name: firstName, last_name: lastName, birth_date: '1984-03-09', mobile_phone: randomPhone() },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === planName);
  assert.ok(plan, `expected Delta ${planName} plan in demo seed`);
  const coverage: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: registered.body.person_id,
    subscriber_relationship: 'self',
    member_id: memberId,
    group_number: 'GRP-W601',
    ordinal: 'primary',
    effective_from: '2020-01-01',
  };
  const added = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const codes = async () =>
    (
      await asUser<ProcedureCodeCatalogPayload>(
        clinician,
        `/api/charts/${encodeURIComponent(registered.body.chart_id)}/procedure-codes`,
      )
    ).body.codes;
  if (priorCrowns.length > 0) {
    const crown = (await codes()).find((entry) => entry.code === CROWN);
    assert.ok(crown, `missing code ${CROWN}`);
    const recorded = await asUser<ChartCommandResult>(
      clinician,
      `/api/charts/${encodeURIComponent(registered.body.chart_id)}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: priorCrowns.map((prior) => ({
            command: 'record_completed_procedure',
            input: {
              chart_id: registered.body.chart_id,
              procedure_code_id: crown.id,
              service_date: shiftDate(book.date, -prior.daysAgo),
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: { numbering_system: 'universal', tooth: prior.tooth, surfaces: null, region_kind: null, region: null },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          })),
        },
      },
    );
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  }
  if (planItems.length > 0) {
    const catalog = await codes();
    const items = planItems.map((item) => {
      const found = catalog.find((entry) => entry.code === item.code);
      assert.ok(found, `missing code ${item.code}`);
      return {
        procedure_code_id: found.id,
        phase: item.phase,
        target: { numbering_system: 'universal', tooth: item.tooth, surfaces: null, region_kind: null, region: null },
        material: null,
        alloy: null,
      };
    });
    const planned = await asUser<ChartCommandResult>(
      clinician,
      `/api/charts/${encodeURIComponent(registered.body.chart_id)}/commands`,
      {
        method: 'POST',
        body: { idempotency_key: crypto.randomUUID(), commands: [{ command: 'plan_items', items }] },
      },
    );
    assert.equal(planned.status, 200, JSON.stringify(planned.body));
  }
  return {
    today: book.date,
    firstName,
    fullName: `${firstName} ${lastName}`,
    patientId: registered.body.patient_id,
    chartId: registered.body.chart_id,
    memberId,
  };
}

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function shownLines(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="estimate-line"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

async function shownTotals(): Promise<string[]> {
  return page.locator('[data-testid="estimate-totals"] td').allTextContents();
}

async function officeTimeZone(): Promise<string> {
  const response = await pageJson(page, '/api/offices');
  assert.equal(response.ok, true);
  return (response.body as OfficePayload[])[0]?.timezone ?? '';
}

function formattedCalculated(iso: string, timeZone: string): string {
  const instant = new Date(iso);
  const day = new Intl.DateTimeFormat('en-US', { timeZone, month: 'short', day: 'numeric', year: 'numeric' }).format(instant);
  const time = new Intl.DateTimeFormat('en-US', { timeZone, hour: 'numeric', minute: '2-digit', hour12: true }).format(instant);
  return `Calculated ${day} ${time}`;
}

test('W6-01: Control+Space p t shows practice fee, allowed, contractual write-off, insurance estimate and patient portion matching GET /api/charts/{id}/estimate', async () => {
  const patient = await seedPpoPatient('MB-W601');
  await openChartAsClinician(page, patient.firstName);
  const zone = await officeTimeZone();
  await page.startKeyboardOnly();

  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), '14 demo-crn');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan Crown #14');
  await page.press('Enter');
  await expect(page.getByTestId('plan-item')).toHaveCount(1);

  const liveResponse = await pageJson(page, `/api/charts/${encodeURIComponent(patient.chartId)}/estimate`);
  assert.equal(liveResponse.status, 200, JSON.stringify(liveResponse.body));
  const live = liveResponse.body as ChartEstimatePayload;
  assert.equal(live.lines.length, 1);
  assert.deepEqual(
    [
      live.lines[0].fee_cents,
      live.lines[0].allowed_cents,
      live.lines[0].writeoff_cents,
      live.lines[0].insurer_cents,
      live.lines[0].patient_cents,
    ],
    [145_000, 118_000, 27_000, 59_000, 59_000],
  );
  assert.deepEqual(live.totals, {
    fee_cents: 145_000,
    writeoff_cents: 27_000,
    insurer_cents: 59_000,
    patient_cents: 59_000,
  });

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-title')).toHaveText('Treatment estimate');
  await expect(page.getByTestId('estimate-patient')).toHaveText(patient.fullName);
  await expect(page.getByTestId('estimate-coverage')).toHaveText('Primary · Delta · PPO 50 · Member MB-W601 · Not verified');
  await expect(page.getByTestId('estimate-calculated')).toHaveText(formattedCalculated(live.calculated_at, zone));
  assert.deepEqual(await page.getByTestId('estimate-phase').allTextContents(), ['Phase 1']);
  assert.deepEqual(await shownLines(), [
    [
      'DEMO-CRN · #14 · Crown',
      dollars(live.lines[0].fee_cents ?? 0),
      dollars(live.lines[0].allowed_cents ?? 0),
      dollars(live.lines[0].writeoff_cents ?? 0),
      dollars(live.lines[0].insurer_cents ?? 0),
      dollars(live.lines[0].patient_cents ?? 0),
    ],
  ]);
  assert.deepEqual(await shownTotals(), [
    'Total',
    '$1450.00',
    '$1180.00',
    '$270.00',
    '$590.00',
    '$590.00',
  ]);
  await expect(page.getByTestId('estimate-disclaimer')).toHaveText(ESTIMATE_DISCLAIMER);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);
});

const FIVE_YEARS_IN_DAYS = 1826;
const PPO_80_MAX = 'PPO 80 Max';

test('W11-07: a crown planned on 14 five years after the last, under a payer that replaces a crown on the same tooth once in 10 years, shows the Frequency limit chip and its sentence, the full fee as the patient portion, and the crown on 15 is still paid', async () => {
  const patient = await seedPpoPatient('MB-W1107', [{ code: CROWN, tooth: '15', phase: 1 }], {
    planName: PPO_80_MAX,
    priorCrowns: [{ tooth: '14', daysAgo: FIVE_YEARS_IN_DAYS }],
  });
  const lastCrown = shortDate(shiftDate(patient.today, -FIVE_YEARS_IN_DAYS));
  const limitNote = `Delta pays for a crown on the same tooth once in 120 months. The last on #14 was ${lastCrown}, so no insurance payment is expected and the full fee is the patient's. The payer's EOB decides.`;
  const yearNote = `Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, ${patient.today.slice(0, 4)}. The payer's EOB decides.`;
  await openChartAsClinician(page, patient.firstName);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-item')).toHaveCount(1);
  assert.deepEqual(await page.getByTestId('basis-mark').allTextContents(), ['est.']);

  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), '14 demo-crn');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan Crown #14');
  await page.press('Enter');
  await expect(page.getByTestId('plan-item')).toHaveCount(2);

  assert.deepEqual(await page.getByTestId('basis-mark').allTextContents(), ['est.', 'Frequency limit']);
  await expect(page.getByTestId('basis-mark').nth(0)).toHaveAttribute('title', `Estimate: ${yearNote}`);
  await expect(page.getByTestId('basis-mark').nth(1)).toHaveAttribute('title', `Frequency limit: ${limitNote}`);

  const liveResponse = await pageJson(page, `/api/charts/${encodeURIComponent(patient.chartId)}/estimate`);
  assert.equal(liveResponse.status, 200, JSON.stringify(liveResponse.body));
  const live = liveResponse.body as ChartEstimatePayload;
  assert.deepEqual(
    live.lines.map((line) => [line.target, line.fee_cents, line.allowed_cents, line.writeoff_cents, line.insurer_cents, line.patient_cents, line.basis?.kind]),
    [
      ['15', 145_000, 118_000, 27_000, 90_400, 27_600, 'estimate'],
      ['14', 145_000, 145_000, 0, 0, 145_000, 'frequency_limit'],
    ],
  );

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #15 · Crown', '$1450.00', '$1180.00', '$270.00', '$904.00', '$276.00'],
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1450.00', '$0.00', '$0.00', '$1450.00'],
  ]);
  assert.deepEqual(await shownTotals(), ['Total', '$2900.00', '$2630.00', '$270.00', '$904.00', '$1726.00']);
  assert.deepEqual(await page.locator('[data-testid="estimate-basis"] p').allTextContents(), [yearNote, limitNote]);
  await expect(page.getByTestId('estimate-disclaimer')).toHaveText(ESTIMATE_DISCLAIMER);
});

test('Control+Space p t from the Schedule opens Estimate with multi-phase items in phase order and totals matching the server', async () => {
  const patient = await seedPpoPatient('MB-PHASES', [
    { code: BUILDUP, tooth: '14', phase: 2 },
    { code: CROWN, tooth: '14', phase: 1 },
  ]);
  await openDayBook(page, DEMO_USERS.clinician);
  const liveResponse = await pageJson(page, `/api/charts/${encodeURIComponent(patient.chartId)}/estimate`);
  assert.equal(liveResponse.status, 200, JSON.stringify(liveResponse.body));
  const live = liveResponse.body as ChartEstimatePayload;
  assert.equal(live.lines.length, 2);

  await page.startKeyboardOnly();
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, patient.firstName);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.estimate')).toBeVisible();
  await page.press('t');
  await expect(page.getByTestId('estimate-card')).toBeVisible();

  await expect(page.getByTestId('estimate-patient')).toHaveText(patient.fullName);
  await expect(page.getByTestId('estimate-coverage')).toHaveText('Primary · Delta · PPO 50 · Member MB-PHASES · Not verified');
  assert.deepEqual(await page.getByTestId('estimate-phase').allTextContents(), ['Phase 1', 'Phase 2']);
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$590.00', '$590.00'],
    ['DEMO-BLD · #14 · Core buildup', '$350.00', '$285.00', '$65.00', '$142.50', '$142.50'],
  ]);
  assert.deepEqual(await shownTotals(), [
    'Total',
    dollars(live.totals.fee_cents),
    '$1465.00',
    dollars(live.totals.writeoff_cents ?? 0),
    dollars(live.totals.insurer_cents ?? 0),
    dollars(live.totals.patient_cents ?? 0),
  ]);
  await expect(page.getByTestId('estimate-disclaimer')).toHaveText(ESTIMATE_DISCLAIMER);
});

test('Estimate shows the empty state and disclaimer when a patient has no open treatment plan items', async () => {
  await openChartAsClinician(page, EMPTY_PATIENT);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-empty')).toHaveText(NO_ESTIMATE_ITEMS);
  await expect(page.getByTestId('estimate-table')).toHaveCount(0);
  await expect(page.getByTestId('estimate-disclaimer')).toHaveText(ESTIMATE_DISCLAIMER);
});

test('p calls window.print once and print CSS hides non-print-host shell elements over a chart with a perio report without ReportCard mounted, ? lists Print, card swallows keys, and Esc closes', async () => {
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'v', 'e', '1']);
  await expect(page.getByTestId('perio-report')).toHaveCount(1);

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-patient')).toHaveText(`${MARISOL} · C-1001`);
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Print estimate');
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  const probe = (await page.evalScript(PRINT_PROBE)).result as PrintProbe;
  assert.ok(probe.others.length >= 2);
  assert.deepEqual(probe.others, probe.others.map(() => 'none'));
  assert.deepEqual(
    { ...probe, others: [] },
    { others: [], card: 'visible', table: true, disclaimer: true, scrim: false, close: false, keys: false },
  );

  await page.press('?');
  await expect(page.getByTestId('key-list')).toContainText('Estimate');
  await expect(page.getByTestId('key-list')).toContainText('Print');
  await page.press('Escape');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('estimate-card')).toBeVisible();

  const cursor = await page.fetchCursor();
  for (const key of ['Control+Space', '/', 'j', 'k', 'q']) await page.press(key);
  await page.pressUndo();
  await delay(300);
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('estimate-card')).toBeVisible();

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
});

test('patient.estimate is disabled with no current patient and dimmed with Needs chart.view for stock front desk, sending no estimate read', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p']);
  const estimateRow = page.getByTestId('menu-row-patient.estimate');
  await expect(estimateRow).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-patient.estimate')).toHaveText('Find a patient first');
  const noPatientCursor = await page.fetchCursor();
  await page.press('t');
  await untilRequestsSettle(page);
  assert.deepEqual((await page.fetchLog()).slice(noPatientCursor).filter((entry) => entry.url.includes('/estimate')), []);
  await page.press('Escape');
  await page.press('Escape');

  await page.reset();
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'Marisol');
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  const dimmedRow = page.getByTestId('menu-row-patient.estimate');
  await expect(dimmedRow).toBeVisible();
  await expect(dimmedRow).toHaveClass(/dimmed/);
  await expect(dimmedRow).toContainText('Needs chart access');
  const deniedCursor = await page.fetchCursor();
  await page.press('t');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu.getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
  assert.deepEqual((await page.fetchLog()).slice(deniedCursor).filter((entry) => entry.url.includes('/estimate')), []);
});

async function settledEstimateRead(cursor: number, path: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path) && entry.done)) return;
    await delay(50);
  }
  throw new Error(`${path} never settled`);
}

test('while GET /api/charts/{id}/estimate is held on first open Esc cancels it and the late answer opens no card and shows no toast', async () => {
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await page.setFetchRules([{ urlIncludes: '/estimate', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await requested(cursor, '/estimate');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await expect(page.getByTestId('estimate-card')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await settledEstimateRead(cursor, '/estimate');
    await delay(200);
    assert.equal(await page.getByTestId('estimate-card').count(), 0);
    assert.equal(await page.getByTestId('registration-toast').count(), 0);
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant: closing EstimateCard by pointer during a held GET /api/charts/{id}/estimate (200 and 500) leaves the card closed with no error toast', () =>
  guard(page, 'pointer close during held estimate read (200 and 500)', async () => {
    await openChartAsClinician(page, MARISOL);
    const chartId = await chartIdNamed(page, MARISOL);
    const estimatePath = `/api/charts/${encodeURIComponent(chartId)}/estimate`;

    for (const rule of [
      { urlIncludes: estimatePath, method: 'GET', holdFirst: true, holdUntilReleased: true },
      { urlIncludes: estimatePath, method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError() },
    ]) {
      await page.setFetchRules([]);
      await pressSequence(page, ['Control+Space', 'p', 't']);
      await expect(page.getByTestId('estimate-card')).toBeVisible();
      await page.setFetchRules([rule]);
      const cursor = await page.fetchCursor();
      try {
        await page.press('?');
        await expect(page.getByTestId('key-list')).toBeVisible();
        await pressSequence(page, ['e', 's', 't', 'i', 'm', 'a', 't', 'e']);
        await expect(page.locator('#key-binding-patient\\.estimate')).toHaveClass(/hi/);
        await page.press('Enter');
        await requested(cursor, estimatePath);
        await expect(page.locator(WORKING_BAR)).toHaveCount(1);
        await page.locator('[data-testid="estimate-card"] .close').click();
        await expect(page.getByTestId('estimate-card')).toHaveCount(0);
        await page.releaseHold();
        await settledEstimateRead(cursor, estimatePath);
        await delay(200);
        assert.equal(await page.getByTestId('estimate-card').count(), 0);
        assert.equal(await page.getByTestId('registration-toast').count(), 0);
      } finally {
        await page.releaseHold();
      }
    }
  }));
