import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ClaimCreatedPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  LedgerPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openChartAsClinician, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { shiftDate } from '../src/lib/time.ts';

const page = new Browser('prakari-keyboard-annual-max', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser } = ledgerKit(page);

const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const PPO_80_MAX = 'PPO 80 Max';
const MARISOL = 'Marisol Vega';

function letters(length: number): string {
  const alphabet = 'abcdefghijklmnopqrstuvwxyz';
  let text = '';
  for (let index = 0; index < length; index += 1) text += alphabet[Math.floor(Math.random() * alphabet.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function randomPhone(): string {
  let tail = '';
  for (let index = 0; index < 4; index += 1) tail += String(Math.floor(Math.random() * 10));
  return `555018${tail}`;
}

async function shownLines(): Promise<string[][]> {
  return (
    await page.evalScript(
      `Array.from(document.querySelectorAll('[data-testid="estimate-line"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    )
  ).result as string[][];
}

type FamilyFixture = {
  parentFirst: string;
  parentPatientId: string;
  parentChartId: string;
  parentCoverageId: string;
  childFirst: string;
  childPatientId: string;
  childChartId: string;
  today: string;
  paidServiceDate: string;
};

async function seedFamilyOnPpo80Max(): Promise<FamilyFixture> {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const lastName = letters(8);
  const parentFirst = letters(8);
  const childFirst = letters(8);

  const parent = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: { first_name: parentFirst, last_name: lastName, birth_date: '1982-04-12', mobile_phone: randomPhone() },
      responsible_person_id: null,
    },
  });
  assert.equal(parent.status, 201, JSON.stringify(parent.body));

  const child = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: { first_name: childFirst, last_name: lastName, birth_date: '2014-06-15', mobile_phone: randomPhone() },
      responsible_person_id: parent.body.person_id,
    },
  });
  assert.equal(child.status, 201, JSON.stringify(child.body));

  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === PPO_80_MAX);
  assert.ok(plan, `missing ${PPO_80_MAX}`);

  const parentCovReq: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: parent.body.person_id,
    subscriber_relationship: 'self',
    member_id: 'MB-W509-P',
    group_number: 'GRP-W509',
    ordinal: 'primary',
    effective_from: '2020-01-01',
  };
  const parentCov = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${parent.body.patient_id}/coverage`, {
    method: 'POST',
    body: parentCovReq,
  });
  assert.equal(parentCov.status, 200, JSON.stringify(parentCov.body));

  const childCovReq: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: parent.body.person_id,
    subscriber_relationship: 'child',
    member_id: 'MB-W509-C',
    group_number: 'GRP-W509',
    ordinal: 'primary',
    effective_from: '2020-01-01',
  };
  const childCov = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${child.body.patient_id}/coverage`, {
    method: 'POST',
    body: childCovReq,
  });
  assert.equal(childCov.status, 200, JSON.stringify(childCov.body));

  const verifyNoMax = await asUser<unknown>(
    frontDesk,
    `/api/patients/${parent.body.patient_id}/coverage/${parentCov.body.coverage_id}/verifications`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        outcome: 'benefits_confirmed',
        verified_on: book.date,
        terminated_on: null,
        source: 'portal',
        reference: 'ELIG-NO-MAX',
        annual_max_remaining_cents: null,
        deductible_remaining_cents: null,
      },
    },
  );
  assert.equal(verifyNoMax.status, 200, JSON.stringify(verifyNoMax.body));

  const catalog = (
    await asUser<ProcedureCodeCatalogPayload>(
      clinician,
      `/api/charts/${encodeURIComponent(parent.body.chart_id)}/procedure-codes`,
    )
  ).body.codes;
  const crown = catalog.find((entry) => entry.code === CROWN);
  const buildup = catalog.find((entry) => entry.code === BUILDUP);
  assert.ok(crown && buildup);

  const paidServiceDate = book.date.endsWith('-01-01') ? book.date : shiftDate(book.date, -1);
  const completed = await asUser<ChartCommandResult>(
    clinician,
    `/api/charts/${encodeURIComponent(parent.body.chart_id)}/commands`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'record_completed_procedure',
            input: {
              chart_id: parent.body.chart_id,
              procedure_code_id: crown.id,
              service_date: paidServiceDate,
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
          {
            command: 'record_completed_procedure',
            input: {
              chart_id: parent.body.chart_id,
              procedure_code_id: buildup.id,
              service_date: paidServiceDate,
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    },
  );
  assert.equal(completed.status, 200, JSON.stringify(completed.body));

  const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${parent.body.patient_id}/ledger`);
  assert.equal(ledger.status, 200);
  const procIds = ledger.body.uncharged.map((entry) => entry.procedure_id);
  assert.equal(procIds.length, 2);
  const charged = await asUser<unknown>(billing, `/api/patients/${parent.body.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: procIds },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));

  const claimCreated = await asUser<ClaimCreatedPayload>(billing, `/api/patients/${parent.body.patient_id}/claims`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: parentCov.body.coverage_id,
      procedure_ids: procIds,
      document_ids: [],
    },
  });
  assert.equal(claimCreated.status, 200, JSON.stringify(claimCreated.body));

  const submitted = await asUser<unknown>(billing, `/api/claims/${claimCreated.body.claim_id}/submit`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(submitted.status, 200, JSON.stringify(submitted.body));

  const crownProc = ledger.body.uncharged.find((entry) => entry.code === CROWN);
  const buildupProc = ledger.body.uncharged.find((entry) => entry.code === BUILDUP);
  assert.ok(crownProc && buildupProc);

  const eobPosted = await asUser<unknown>(billing, `/api/claims/${claimCreated.body.claim_id}/eob`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      office_id: book.office_id,
      method: 'check',
      lines: [
        {
          procedure_id: crownProc.procedure_id,
          allowed_cents: 118_000,
          write_off_cents: 27_000,
          paid_cents: 118_000,
          patient_cents: 0,
        },
        {
          procedure_id: buildupProc.procedure_id,
          allowed_cents: 28_500,
          write_off_cents: 6_500,
          paid_cents: 28_500,
          patient_cents: 0,
        },
      ],
    },
  });
  assert.equal(eobPosted.status, 200, JSON.stringify(eobPosted.body));

  for (const chartId of [parent.body.chart_id, child.body.chart_id]) {
    const planned = await asUser<ChartCommandResult>(clinician, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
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
    });
    assert.equal(planned.status, 200, JSON.stringify(planned.body));
  }

  return {
    parentFirst,
    parentPatientId: parent.body.patient_id,
    parentChartId: parent.body.chart_id,
    parentCoverageId: parentCov.body.coverage_id,
    childFirst,
    childPatientId: child.body.patient_id,
    childChartId: child.body.chart_id,
    today: book.date,
    paidServiceDate,
  };
}

test('W5-09: practice accumulator subtracts paid $1465 from $1500 max, k c corrects patient and family accumulators live with Esc cancel, and payer verification updates source label', async () => {
  const family = await seedFamilyOnPpo80Max();
  await openChartAsClinician(page, family.parentFirst);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-annual-max')).toHaveText('Annual max remaining $35.00 (from practice records)');
  await expect(page.getByTestId('estimate-family-annual-max')).toHaveText('Family annual max remaining $1535.00');
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$35.00', '$1145.00'],
  ]);

  const cancelCursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max scope');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max used amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '1200.00');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Correction source (for example, EOB number)');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'EOB 2026-11');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Correct annual max');
  await expect(page.getByTestId('menu-row-confirm')).toContainText(
    'Set patient annual max used to $1200.00 from EOB 2026-11?',
  );
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(
    (await page.fetchLog()).slice(cancelCursor).filter((entry) => entry.method === 'POST'),
    [],
  );
  await expect(page.getByTestId('estimate-annual-max')).toHaveText('Annual max remaining $35.00 (from practice records)');

  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max scope');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max used amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '1200.00');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Correction source (for example, EOB number)');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'EOB 2026-11');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Correct annual max');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'Updated patient annual max used to $1200.00 from EOB 2026-11.',
  );
  await expect(page.getByTestId('estimate-annual-max')).toHaveText(
    'Annual max remaining $300.00 (corrected from EOB: EOB 2026-11)',
  );
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$300.00', '$880.00'],
  ]);

  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max scope');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max used amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '2900.00');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Correction source (for example, EOB number)');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Family EOB 99');
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-confirm')).toContainText(
    'Set family annual max used to $2900.00 from Family EOB 99?',
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'Updated family annual max used to $2900.00 from Family EOB 99.',
  );
  await expect(page.getByTestId('estimate-annual-max')).toHaveText('Annual max remaining $300.00');
  await expect(page.getByTestId('estimate-family-annual-max')).toHaveText(
    'Family annual max remaining $100.00 (corrected from EOB: Family EOB 99)',
  );
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$100.00', '$1080.00'],
  ]);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  await page.press('/');
  await expect(page.getByTestId('menu-filter')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('menu-filter'), family.childFirst);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.estimate')).toBeVisible();
  await page.press('t');
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-annual-max')).toHaveText('Annual max remaining $1500.00');
  await expect(page.getByTestId('estimate-family-annual-max')).toHaveText(
    'Family annual max remaining $100.00 (corrected from EOB: Family EOB 99)',
  );
  assert.deepEqual(await shownLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$100.00', '$1080.00'],
  ]);
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const payerVerify = await asUser<unknown>(
    frontDesk,
    `/api/patients/${family.parentPatientId}/coverage/${family.parentCoverageId}/verifications`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        outcome: 'benefits_confirmed',
        verified_on: family.today,
        terminated_on: null,
        source: 'portal',
        reference: 'PAYER-AMT',
        annual_max_remaining_cents: family.paidServiceDate === family.today ? 151_500 : 5_000,
        deductible_remaining_cents: 0,
      },
    },
  );
  assert.equal(payerVerify.status, 200, JSON.stringify(payerVerify.body));

  await page.press('/');
  await expect(page.getByTestId('menu-filter')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('menu-filter'), family.parentFirst);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.estimate')).toBeVisible();
  await page.press('t');
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-annual-max')).toHaveText('Annual max remaining $50.00 (from payer)');
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);
});

test('k c skips scope step on a plan without family max and is refused naming patient.edit for hygienist with zero POSTs', async () => {
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-family-annual-max')).toHaveCount(0);
  const skipCursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Annual max used amount');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(
    (await page.fetchLog()).slice(skipCursor).filter((entry) => entry.method === 'POST'),
    [],
  );
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  await page.endKeyboardOnly();
  await page.reset();
  await openDayBook(page, DEMO_USERS.hygienist);
  await page.startKeyboardOnly();
  await page.press('/');
  await expect(page.getByTestId('menu-filter')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('menu-filter'), MARISOL);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.estimate')).toBeVisible();
  await page.press('t');
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  const deniedCursor = await page.fetchCursor();
  await page.press('c');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu.getByRole('status')).toContainText('Needs patient editing access.');
  assert.deepEqual(
    (await page.fetchLog()).slice(deniedCursor).filter((entry) => entry.method === 'POST'),
    [],
  );
});
