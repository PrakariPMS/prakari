import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ChartSummaryPayload,
  ClaimCreatedPayload,
  CoverageAddedPayload,
  FeeScheduleSummaryPayload,
  InsurancePlanPayload,
  OfficePayload,
  PatientClaimsPayload,
  ProcedureCodeSummaryPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  DENTIST_ID,
  chartIdOf,
  openChartAsClinician,
  openDayBook,
  pageJson,
  waitForCommand,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, runKeyboardTest, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-fees', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const CROWN_CODE_TEXT = 'DEMO-CRN';
const BUILDUP_CODE_TEXT = 'DEMO-BLD';
const EXTRACTION_CODE_TEXT = 'DEMO-EXT';
const STANDARD_SCHEDULE_NAME = 'Standard';
const ALLOWED_SCHEDULE_NAME = 'Delta PPO allowed';
const COMPOSITE_SCHEDULE_NAME = 'Composite plan fee';
const FELIX_NAME = 'Felix Okonkwo-Bell';
const ODETTE_NAME = 'Odette Brandvold';
const OLD_ALLOWED_CENTS = 118_000;
const NEW_ALLOWED_CENTS = 116_000;
const OLD_BUILDUP_CENTS = 35_000;
const NEW_EXTRACTION_CENTS = 24_500;
const ADULT_BIRTH = '1984-03-09';
const COVERAGE_BEGAN = '2020-01-01';
const W6_FIRST_TOOTH = '14';
const W6_BEFORE_TOOTH = '3';
const W6_AFTER_TOOTH = '19';
const W11_TOOTH = '28';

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

async function asUser<T>(
  cookie: string,
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<{ status: number; body: T }> {
  const response = await page.request(path, {
    method: init?.method ?? 'GET',
    headers: { cookie, 'content-type': 'application/json' },
    body: init?.body === undefined ? undefined : JSON.stringify(init.body),
  });
  return { status: response.status, body: (await response.json()) as T };
}

async function completeCrown(
  clinicianCookie: string,
  billingCookie: string,
  patientId: string,
  chartId: string,
  officeId: string,
  crownCodeId: string,
  tooth: string,
  serviceDate: string,
): Promise<{ procedureId: string; commandId: string }> {
  const response = await asUser<ChartCommandResult>(
    clinicianCookie,
    `/api/charts/${encodeURIComponent(chartId)}/commands`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'complete_procedure',
            input: {
              chart_id: chartId,
              procedure_code_id: crownCodeId,
              service_date: serviceDate,
              provider_id: DENTIST_ID,
              office_id: officeId,
              target: {
                numbering_system: 'universal',
                tooth,
                surfaces: null,
                region_kind: null,
                region: null,
              },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    },
  );
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const commandId = response.body.command_ids[0];
  assert.ok(commandId);
  const claims = (
    await asUser<PatientClaimsPayload>(billingCookie, `/api/patients/${encodeURIComponent(patientId)}/claims`)
  ).body;
  const procedure = claims.unclaimed
    .filter((day) => day.service_date === serviceDate)
    .flatMap((day) => day.procedures)
    .find((entry) => entry.tooth === tooth);
  assert.ok(procedure, `unclaimed crown on tooth ${tooth} for ${serviceDate} not found`);
  return { procedureId: procedure.procedure_id, commandId };
}

async function createClaimFor(
  billingCookie: string,
  patientId: string,
  coverageId: string,
  procedureId: string,
): Promise<string> {
  const response = await asUser<ClaimCreatedPayload>(
    billingCookie,
    `/api/patients/${encodeURIComponent(patientId)}/claims`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: coverageId,
        procedure_ids: [procedureId],
      },
    },
  );
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body.claim_id;
}

test('the Set fee row is dimmed for a front desk user and names setup.catalog', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's']);
  const row = page.getByTestId('menu-row-setup.fees');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs practice catalog setup access');
  await page.press('f');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText(
    'Needs practice catalog setup access',
  );
  await expect(page.getByTestId('menu-title')).toHaveText('Setup');
  assert.deepEqual(
    (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/fee-schedules') || entry.url.includes('/api/procedure-codes')),
    [],
  );
});

test('W6-03: Control+Space s f enters a lower contracted fee effective a future date and historical claims stay at the prior allowed amount while later service dates use the new amount', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(today);
  const beforeDate = shiftDate(today, -2);
  const effectiveDate = shiftDate(today, 30);
  const afterDate = shiftDate(effectiveDate, 1);

  const managerCookie = await sessionFor(DEMO_USERS.manager);
  const frontDeskCookie = await sessionFor(DEMO_USERS.frontDesk);
  const billingCookie = await sessionFor(DEMO_USERS.billing);
  const clinicianCookie = await sessionFor(DEMO_USERS.clinician);

  const offices = (await asUser<OfficePayload[]>(managerCookie, '/api/offices')).body;
  const officeId = offices[0]?.id;
  assert.ok(officeId);
  const schedules = (await asUser<FeeScheduleSummaryPayload[]>(managerCookie, '/api/fee-schedules')).body;
  const allowedSchedule = schedules.find((entry) => entry.name === ALLOWED_SCHEDULE_NAME);
  assert.ok(allowedSchedule);
  const codes = (await asUser<ProcedureCodeSummaryPayload[]>(managerCookie, '/api/procedure-codes')).body;
  const crownCode = codes.find((entry) => entry.code === CROWN_CODE_TEXT);
  assert.ok(crownCode);

  const plans = (await asUser<InsurancePlanPayload[]>(frontDeskCookie, '/api/insurance-plans')).body;
  const deltaPpo = plans.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
  assert.ok(deltaPpo);

  const lastName = `FeeAudit${Date.now()}`;
  const registered = await asUser<RegisteredPatientPayload>(frontDeskCookie, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: 'Nadia',
        last_name: lastName,
        birth_date: ADULT_BIRTH,
        mobile_phone: null,
      },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201);
  const { patient_id: patientId, chart_id: chartId, person_id: personId } = registered.body;

  const coverageBody: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: deltaPpo.insurance_plan_id,
    subscriber_person_id: personId,
    subscriber_relationship: 'self',
    ordinal: 'primary',
    effective_from: COVERAGE_BEGAN,
  };
  const addedCoverage = await asUser<CoverageAddedPayload>(
    frontDeskCookie,
    `/api/patients/${encodeURIComponent(patientId)}/coverage`,
    { method: 'POST', body: coverageBody },
  );
  assert.equal(addedCoverage.status, 200);
  const coverageId = addedCoverage.body.coverage_id;

  const createdClaimIds: string[] = [];
  const createdCommandIds: string[] = [];
  let feeChanged = false;

  try {
    const historicalProc = await completeCrown(
      clinicianCookie,
      billingCookie,
      patientId,
      chartId,
      officeId,
      crownCode.id,
      W6_FIRST_TOOTH,
      beforeDate,
    );
    createdCommandIds.push(historicalProc.commandId);
    const historicalClaimId = await createClaimFor(
      billingCookie,
      patientId,
      coverageId,
      historicalProc.procedureId,
    );
    createdClaimIds.push(historicalClaimId);

    const claimsBeforeChange = (
      await asUser<PatientClaimsPayload>(billingCookie, `/api/patients/${encodeURIComponent(patientId)}/claims`)
    ).body;
    const initialHistorical = claimsBeforeChange.claims.find((entry) => entry.claim_id === historicalClaimId);
    assert.ok(initialHistorical);
    assert.equal(initialHistorical.lines[0]?.allowed_cents, OLD_ALLOWED_CENTS);

    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 's', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('Fee schedule');
    await page.pressText('Delta PPO allowed');
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Procedure code');
    await page.pressText(CROWN_CODE_TEXT);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Effective from');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), effectiveDate);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Fee amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '1160.00');
    await page.press('Enter');
    const expectedConfirm = `Set ${CROWN_CODE_TEXT} on ${ALLOWED_SCHEDULE_NAME} to $1160.00 effective ${shortDate(effectiveDate)}?`;
    await expect(page.getByTestId('menu-title')).toHaveText(expectedConfirm);
    await page.press('Enter');
    const expectedToast = `Set ${CROWN_CODE_TEXT} on ${ALLOWED_SCHEDULE_NAME} to $1160.00 effective ${shortDate(effectiveDate)}`;
    await expect(page.getByTestId('registration-toast')).toHaveText(expectedToast);
    feeChanged = true;

    const cancelCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 's', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('Fee schedule');
    await page.pressText('Delta PPO allowed');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Procedure code');
    await page.pressText(CROWN_CODE_TEXT);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Effective from');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), effectiveDate);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Fee amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '999.00');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Set ${CROWN_CODE_TEXT} on ${ALLOWED_SCHEDULE_NAME} to $999.00 effective ${shortDate(effectiveDate)}?`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog())
        .slice(cancelCursor)
        .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/fee-schedules/')),
      [],
    );

    const beforeProc = await completeCrown(
      clinicianCookie,
      billingCookie,
      patientId,
      chartId,
      officeId,
      crownCode.id,
      W6_BEFORE_TOOTH,
      beforeDate,
    );
    createdCommandIds.push(beforeProc.commandId);
    const beforeClaimId = await createClaimFor(
      billingCookie,
      patientId,
      coverageId,
      beforeProc.procedureId,
    );
    createdClaimIds.push(beforeClaimId);

    const afterProc = await completeCrown(
      clinicianCookie,
      billingCookie,
      patientId,
      chartId,
      officeId,
      crownCode.id,
      W6_AFTER_TOOTH,
      afterDate,
    );
    createdCommandIds.push(afterProc.commandId);
    const afterClaimId = await createClaimFor(
      billingCookie,
      patientId,
      coverageId,
      afterProc.procedureId,
    );
    createdClaimIds.push(afterClaimId);

    const claimsAfterChange = (
      await asUser<PatientClaimsPayload>(billingCookie, `/api/patients/${encodeURIComponent(patientId)}/claims`)
    ).body;
    const historicalAfter = claimsAfterChange.claims.find((entry) => entry.claim_id === historicalClaimId);
    const beforeAfter = claimsAfterChange.claims.find((entry) => entry.claim_id === beforeClaimId);
    const afterAfter = claimsAfterChange.claims.find((entry) => entry.claim_id === afterClaimId);
    assert.ok(historicalAfter);
    assert.ok(beforeAfter);
    assert.ok(afterAfter);
    assert.equal(historicalAfter.lines[0]?.allowed_cents, OLD_ALLOWED_CENTS);
    assert.equal(beforeAfter.lines[0]?.allowed_cents, OLD_ALLOWED_CENTS);
    assert.equal(afterAfter.lines[0]?.allowed_cents, NEW_ALLOWED_CENTS);

    await page.press('/');
    await page.pressText(lastName);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await page.press('m');
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await expect(page.getByTestId('claim-row')).toHaveCount(3);
    const allowedByClaim = new Map<string, string>();
    let previousId: string | null = null;
    for (let step = 0; step < 3; step += 1) {
      if (step > 0) {
        await page.press('j');
        await expect(
          page.locator(`[data-testid="claim-row"][data-claim-id="${previousId}"][data-highlighted="true"]`),
        ).toHaveCount(0);
      }
      const selectedId = await page
        .locator('[data-testid="claim-row"][data-highlighted="true"]')
        .attribute('data-claim-id');
      assert.ok(selectedId);
      previousId = selectedId;
      const allowedText = (await page.locator('[data-testid="claim-detail"] [data-field="allowed"]').text()).trim();
      allowedByClaim.set(selectedId, allowedText);
    }
    assert.equal(allowedByClaim.get(historicalClaimId), '$1180.00');
    assert.equal(allowedByClaim.get(beforeClaimId), '$1180.00');
    assert.equal(allowedByClaim.get(afterClaimId), '$1160.00');
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
  } finally {
    if (feeChanged) {
      await asUser(
        managerCookie,
        `/api/fee-schedules/${encodeURIComponent(allowedSchedule.id)}/fees`,
        {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            procedure_code_id: crownCode.id,
            effective_from: effectiveDate,
            amount_cents: OLD_ALLOWED_CENTS,
          },
        },
      );
    }
    for (const claimId of createdClaimIds) {
      await asUser(billingCookie, `/api/claims/${encodeURIComponent(claimId)}/discard`, {
        method: 'POST',
        body: { idempotency_key: crypto.randomUUID() },
      });
    }
    for (const commandId of createdCommandIds.reverse()) {
      await asUser(clinicianCookie, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: commandId, reason: 'cleanup' }],
        },
      });
    }
  }
});

it('W11-14: an item planned with no fee is accepted without refusal after a fee is entered while the Accept confirm is open', () =>
  runKeyboardTest(
    page,
    'W11-14: an item planned with no fee is accepted without refusal after a fee is entered while the Accept confirm is open',
    async () => {
      await openDayBook(page, DEMO_USERS.manager);
      const today = await page.getByTestId('date-label').attribute('data-date');
      assert.ok(today);
      const managerCookie = await sessionFor(DEMO_USERS.manager);
      const schedules = (await asUser<FeeScheduleSummaryPayload[]>(managerCookie, '/api/fee-schedules')).body;
      const compositeSchedule = schedules.find((entry) => entry.name === COMPOSITE_SCHEDULE_NAME);
      assert.ok(compositeSchedule);
      const codes = (await asUser<ProcedureCodeSummaryPayload[]>(managerCookie, '/api/procedure-codes')).body;
      const extractionCode = codes.find((entry) => entry.code === EXTRACTION_CODE_TEXT);
      assert.ok(extractionCode);

      await openChartAsClinician(page, FELIX_NAME);
      await page.startKeyboardOnly();
      const chartId = await chartIdOf(page);

      const liveSummary = async (): Promise<ChartSummaryPayload> => {
        const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
        assert.equal(response.ok, true);
        return response.body as ChartSummaryPayload;
      };

      const planCursor = await page.fetchCursor();
      await page.press('Space');
      await typeIntoFocused(page, page.getByTestId('quick-line'), `p ${W11_TOOTH} x`);
      await page.press('Enter');
      await waitForCommand(page, planCursor, (entry) => entry.ok);
      await expect(page.getByTestId('chart-toast')).toBeVisible();
      await page.press('Escape');
      await page.press('Escape');

      const before = (await liveSummary()).plan?.items.find((item) => item.target === W11_TOOTH);
      assert.ok(before, `planned item on tooth ${W11_TOOTH} was not recorded`);
      assert.equal(before.fee_cents, null);
      assert.equal(before.estimate, null);

      await pressSequence(page, ['Control+k', 'r', 'a']);
      await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
      const rows = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
      const position = rows.findIndex((text) => text.startsWith(`#${W11_TOOTH} `));
      assert.notEqual(position, -1, `tooth ${W11_TOOTH} is not offered: ${rows.join(' | ')}`);
      await page.press(String(position + 1));
      await expect(page.getByTestId('menu-title')).toHaveText('Accept');
      const confirmText = (await page.locator('[data-testid^="menu-row-"] .label').text()).trim();
      assert.equal(confirmText, `Accept #${W11_TOOTH} ${before.code} ${before.label} for ${FELIX_NAME}?`);

      const setFeeReply = await asUser(
        managerCookie,
        `/api/fee-schedules/${encodeURIComponent(compositeSchedule.id)}/fees`,
        {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            procedure_code_id: extractionCode.id,
            effective_from: today,
            amount_cents: NEW_EXTRACTION_CENTS,
          },
        },
      );
      assert.equal(setFeeReply.status, 200);

      const afterFee = (await liveSummary()).plan?.items.find((item) => item.target === W11_TOOTH);
      assert.ok(afterFee);
      assert.equal(afterFee.fee_cents, NEW_EXTRACTION_CENTS);

      const acceptCursor = await page.fetchCursor();
      await page.press('Enter');
      const acceptPost = await waitForCommand(
        page,
        acceptCursor,
        (entry) => entry.requestBody.includes('accept_plan_item'),
      );
      assert.equal(acceptPost.status, 200);
      await expect(page.getByTestId('chart-toast')).toContainText(`Accepted #${W11_TOOTH} `);
      await expect(page.getByTestId('chart-status')).toHaveCount(0);
      const afterAccept = (await liveSummary()).plan?.items.find((item) => item.target === W11_TOOTH);
      assert.equal(afterAccept?.decision?.decision, 'accepted');
    },
    () => [],
  ));

test('W6-04: raising a practice UCR fee via Control+Space s f leaves contracted fees unchanged, shows payers whose share fell on Control+Space t f, and keeps existing treatment plans at their presented-date fee', async () => {
  const readCells = async (selector: string): Promise<string[][]> => {
    const out = await page.evalScript(
      `Array.from(document.querySelectorAll(${JSON.stringify(selector)})).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => (cell.textContent ?? '').trim()))`,
    );
    return out.result as string[][];
  };

  await openChartAsClinician(page, ODETTE_NAME);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-item')).toHaveCount(1);
  await expect(page.getByTestId('plan-item').locator('.what')).toContainText('#4 · DEMO-BLD Core buildup · $350');
  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  assert.deepEqual(await readCells('[data-testid="estimate-line"]'), [
    ['DEMO-BLD · #4 · Core buildup', '$350.00', '—', '—', '—', '—'],
  ]);
  assert.deepEqual(await readCells('[data-testid="estimate-totals"]'), [
    ['Total', '$350.00', '—', '—', '—', '—'],
  ]);
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  await openDayBook(page, DEMO_USERS.manager);
  const today = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(today);

  const managerCookie = await sessionFor(DEMO_USERS.manager);
  const frontDeskCookie = await sessionFor(DEMO_USERS.frontDesk);
  const clinicianCookie = await sessionFor(DEMO_USERS.clinician);

  const offices = (await asUser<OfficePayload[]>(managerCookie, '/api/offices')).body;
  const officeId = offices[0]?.id;
  assert.ok(officeId);
  const schedules = (await asUser<FeeScheduleSummaryPayload[]>(managerCookie, '/api/fee-schedules')).body;
  const standardSchedule = schedules.find((entry) => entry.name === STANDARD_SCHEDULE_NAME);
  assert.ok(standardSchedule);
  const codes = (await asUser<ProcedureCodeSummaryPayload[]>(managerCookie, '/api/procedure-codes')).body;
  const buildupCode = codes.find((entry) => entry.code === BUILDUP_CODE_TEXT);
  assert.ok(buildupCode);
  const plans = (await asUser<InsurancePlanPayload[]>(frontDeskCookie, '/api/insurance-plans')).body;
  const deltaPpo50 = plans.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO 50');
  assert.ok(deltaPpo50);

  let feeChanged = false;
  try {
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 's', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('Fee schedule');
    await page.pressText(STANDARD_SCHEDULE_NAME);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Procedure code');
    await page.pressText(BUILDUP_CODE_TEXT);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Effective from');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), today);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Fee amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '400.00');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Set ${BUILDUP_CODE_TEXT} on ${STANDARD_SCHEDULE_NAME} to $400.00 effective ${shortDate(today)}?`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Set ${BUILDUP_CODE_TEXT} on ${STANDARD_SCHEDULE_NAME} to $400.00 effective ${shortDate(today)}`,
    );
    feeChanged = true;

    await pressSequence(page, ['Control+Space', 't', 'f']);
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Contracted fees');
    const reportRows = await readCells('[data-testid="report-row"]');
    const buildupRows = reportRows.filter((row) => row[2] === BUILDUP_CODE_TEXT);
    assert.equal(buildupRows.length, 4);
    assert.deepEqual(reportRows.slice(0, buildupRows.length), buildupRows);
    for (const row of buildupRows) {
      assert.equal(row[0], 'Delta');
      assert.equal(row[3], '$400.00');
      assert.equal(row[4], '$285.00');
      assert.equal(row[5], '71.3%');
      assert.equal(row[6], '81.4%');
      assert.equal(row[7], shortDate(today));
    }
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    await openChartAsClinician(page, ODETTE_NAME);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('plan-item')).toHaveCount(1);
    await expect(page.getByTestId('plan-item').locator('.what')).toContainText('#4 · DEMO-BLD Core buildup · $350');
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    assert.deepEqual(await readCells('[data-testid="estimate-line"]'), [
      ['DEMO-BLD · #4 · Core buildup', '$350.00', '—', '—', '—', '—'],
    ]);
    assert.deepEqual(await readCells('[data-testid="estimate-totals"]'), [
      ['Total', '$350.00', '—', '—', '—', '—'],
    ]);
    await page.press('Escape');
    await expect(page.getByTestId('estimate-card')).toHaveCount(0);

    const lastName = `NewPlan${Date.now()}`;
    const registered = await asUser<RegisteredPatientPayload>(frontDeskCookie, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: officeId,
        person: {
          first_name: 'Elena',
          last_name: lastName,
          birth_date: ADULT_BIRTH,
          mobile_phone: null,
        },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201);
    const { patient_id: newPatientId, chart_id: newChartId, person_id: newPersonId } = registered.body;
    const covResp = await asUser<CoverageAddedPayload>(
      frontDeskCookie,
      `/api/patients/${encodeURIComponent(newPatientId)}/coverage`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          insurance_plan_id: deltaPpo50.insurance_plan_id,
          subscriber_person_id: newPersonId,
          subscriber_relationship: 'self',
          ordinal: 'primary',
          effective_from: COVERAGE_BEGAN,
        },
      },
    );
    assert.equal(covResp.status, 200);
    const planResp = await asUser<ChartCommandResult>(
      clinicianCookie,
      `/api/charts/${encodeURIComponent(newChartId)}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'plan_items',
              items: [
                {
                  procedure_code_id: buildupCode.id,
                  phase: 1,
                  target: {
                    numbering_system: 'universal',
                    tooth: '14',
                    surfaces: null,
                    region_kind: null,
                    region: null,
                  },
                  material: null,
                  alloy: null,
                },
              ],
            },
          ],
        },
      },
    );
    assert.equal(planResp.status, 200, JSON.stringify(planResp.body));

    await openChartAsClinician(page, `Elena ${lastName}`);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('plan-item').locator('.what')).toContainText('#14 · DEMO-BLD Core buildup · $400');
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    assert.deepEqual(await readCells('[data-testid="estimate-line"]'), [
      ['DEMO-BLD · #14 · Core buildup', '$400.00', '$285.00', '$115.00', '$142.50', '$142.50'],
    ]);
    assert.deepEqual(await readCells('[data-testid="estimate-totals"]'), [
      ['Total', '$400.00', '$285.00', '$115.00', '$142.50', '$142.50'],
    ]);
    await page.press('Escape');
    await expect(page.getByTestId('estimate-card')).toHaveCount(0);
  } finally {
    if (feeChanged) {
      await asUser(
        managerCookie,
        `/api/fee-schedules/${encodeURIComponent(standardSchedule.id)}/fees`,
        {
          method: 'POST',
          body: {
            idempotency_key: crypto.randomUUID(),
            procedure_code_id: buildupCode.id,
            effective_from: today,
            amount_cents: OLD_BUILDUP_CENTS,
          },
        },
      );
    }
  }
});
