import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  ChartCommandResult,
  InsurancePlanPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { findPatientByKeys } from './emergency.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-dhmo', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PROPHY_CODE = 'DEMO-PROPHY';
const COMPOSITE_CODE = 'D2392';
const DHMO_CARRIER = 'DeltaCare USA';
const DHMO_SCHEDULE_NAME = 'DeltaCare USA DHMO';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

function randomLetters(length: number): string {
  let out = '';
  for (let index = 0; index < length; index += 1) {
    out += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  }
  return out[0].toUpperCase() + out.slice(1);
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

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toContainText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function registerFreshPatient(
  frontDeskCookie: string,
  officeId: string,
): Promise<{ firstName: string; fullName: string; patientId: string; chartId: string }> {
  const firstName = `Dhmo${randomLetters(6)}`;
  const lastName = `Test${randomLetters(6)}`;
  const registered = await asUser<RegisteredPatientPayload>(frontDeskCookie, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: firstName,
        last_name: lastName,
        birth_date: '1986-05-14',
        mobile_phone: null,
      },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  return {
    firstName,
    fullName: `${firstName} ${lastName}`,
    patientId: registered.body.patient_id,
    chartId: registered.body.chart_id,
  };
}

test('enrolling a patient in a DHMO plan applies the zero-copay fee schedule, bills zero on the ledger, and creates a capitation encounter claim', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const patient = await registerFreshPatient(frontDesk, book.office_id);

  await page.startKeyboardOnly();
  await findPatientByKeys(page, patient.firstName, patient.fullName);

  await pressSequence(page, ['Control+Space', 'p', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Insurance plan');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'DeltaCare');
  const dhmoOption = page.locator('[data-testid^="menu-row-"]').first();
  await expect(dhmoOption).toContainText('DeltaCare USA · DHMO · capitation $18.50/mo');
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Subscriber');
  await page.press('s');

  await typeStep('Member id', 'DC-77401');
  await typeStep('Group number', '');
  await typeStep('Effective from', '2020-01-01');

  await expect(page.getByTestId('menu-title')).toHaveText('Order');
  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toBeVisible();

  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card')).toContainText(
    'DeltaCare USA · DHMO · capitation $18.50/mo',
  );
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);

  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${encodeURIComponent(patient.chartId)}/procedure-codes`,
  );
  const prophyCode = catalog.body.codes.find((code) => code.code === PROPHY_CODE);
  const compositeCode = catalog.body.codes.find((code) => code.code === COMPOSITE_CODE);
  assert.ok(prophyCode, `missing ${PROPHY_CODE}`);
  assert.ok(compositeCode, `missing ${COMPOSITE_CODE}`);

  const planned = await asUser<ChartCommandResult>(
    clinician,
    `/api/charts/${encodeURIComponent(patient.chartId)}/commands`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'plan_items',
            items: [
              {
                procedure_code_id: prophyCode.id,
                target: {
                  numbering_system: null,
                  tooth: null,
                  surfaces: null,
                  region_kind: 'whole_mouth',
                  region: null,
                },
                phase: 1,
                material: null,
                alloy: null,
              },
              {
                procedure_code_id: compositeCode.id,
                target: {
                  numbering_system: 'universal',
                  tooth: '14',
                  surfaces: 'MO',
                  region_kind: null,
                  region: null,
                },
                phase: 1,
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

  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, patient.firstName, patient.fullName);
  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-coverage')).toContainText(
    'DeltaCare USA · DHMO · capitation $18.50/mo',
  );
  const estimateLines = page.getByTestId('estimate-line');
  await expect(estimateLines).toHaveCount(2);
  assert.deepEqual(
    await page.locator('[data-testid="estimate-line"] [data-column="allowed"]').allTextContents(),
    ['$0.00', '$0.00'],
  );
  assert.deepEqual(
    await page.locator('[data-testid="estimate-line"] [data-column="insurer"]').allTextContents(),
    ['$0.00', '$0.00'],
  );
  assert.deepEqual(
    await page.locator('[data-testid="estimate-line"] [data-column="patient"]').allTextContents(),
    ['$0.00', '$0.00'],
  );
  await expect(
    page.getByTestId('estimate-totals').locator('[data-column="patient"]'),
  ).toHaveText('$0.00');
  await expect(
    page.getByTestId('estimate-totals').locator('[data-column="insurer"]'),
  ).toHaveText('$0.00');
  await expect(page.getByTestId('estimate-basis')).toContainText('DHMO fee schedule');
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  const completed = await asUser<ChartCommandResult>(
    clinician,
    `/api/charts/${encodeURIComponent(patient.chartId)}/commands`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'complete_procedure',
            input: {
              chart_id: patient.chartId,
              procedure_code_id: prophyCode.id,
              service_date: book.date,
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: {
                numbering_system: null,
                tooth: null,
                surfaces: null,
                region_kind: 'whole_mouth',
                region: null,
              },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
          {
            command: 'complete_procedure',
            input: {
              chart_id: patient.chartId,
              procedure_code_id: compositeCode.id,
              service_date: book.date,
              provider_id: DENTIST_ID,
              office_id: book.office_id,
              target: {
                numbering_system: 'universal',
                tooth: '14',
                surfaces: 'MO',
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
  assert.equal(completed.status, 200, JSON.stringify(completed.body));

  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, patient.firstName, patient.fullName);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(2);
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('ledger-uncharged')).toHaveCount(0);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(2);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');

  const claimRow = page.getByTestId('claim-row').first();
  await expect(claimRow).toHaveAttribute('data-claim-kind', 'encounter');
  await expect(page.getByTestId('claim-summary')).toContainText('Capitation encounter');
  await expect(page.getByTestId('claim-kind-note')).toContainText('Capitation encounter');
  const claimLines = page.getByTestId('claim-line');
  await expect(claimLines).toHaveCount(2);
  assert.deepEqual(
    await page.locator('[data-testid="claim-line"] [data-field="allowed"]').allTextContents(),
    ['$0.00', '$0.00'],
  );
  assert.deepEqual(
    await page.locator('[data-testid="claim-line"] [data-field="expected"]').allTextContents(),
    ['$0.00', '$0.00'],
  );

  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText('Submit');
  await page.press('Enter');
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');

  await page.press('c');
  await expect(page.getByTestId('menu-title')).toContainText('Close');
  await page.press('Enter');
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
  await expect(page.getByTestId('claim-summary')).toContainText('Capitation encounter');
});

test('setup DHMO plan (s d) creates a DHMO plan with monthly capitation and is gated on setup.catalog', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's']);
  const dhmoRow = page.getByTestId('menu-row-setup.dhmo_plan');
  await expect(dhmoRow).toBeVisible();
  await expect(dhmoRow).toHaveClass(/dimmed/);
  await expect(dhmoRow).toContainText('Needs practice catalog setup access');
  await page.press('d');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText(
    'Needs practice catalog setup access',
  );
  assert.deepEqual(
    (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/dhmo-plans')),
    [],
  );
  await page.press('Escape');

  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const planName = `DHMO ${randomLetters(5)}`;
  const cancelCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's', 'd']);
  await typeStep('DHMO carrier name', DHMO_CARRIER);
  await typeStep('DHMO plan name', planName);
  await typeStep('Monthly capitation per member', '21.50');

  await expect(page.getByTestId('menu-title')).toHaveText('DHMO copay fee schedule');
  await page.pressText(DHMO_SCHEDULE_NAME);
  await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toContainText(
    `Create DHMO plan ${DHMO_CARRIER} · ${planName}`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog())
      .slice(cancelCursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/dhmo-plans')),
    [],
  );

  await pressSequence(page, ['Control+Space', 's', 'd']);
  await typeStep('DHMO carrier name', DHMO_CARRIER);
  await typeStep('DHMO plan name', planName);
  await typeStep('Monthly capitation per member', '21.50');

  await expect(page.getByTestId('menu-title')).toHaveText('DHMO copay fee schedule');
  await page.pressText(DHMO_SCHEDULE_NAME);
  await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toContainText(
    `Create DHMO plan ${DHMO_CARRIER} · ${planName}`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText(
    `Created DHMO plan ${DHMO_CARRIER} · ${planName} ($21.50/mo)`,
  );

  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  assert.equal(plans.status, 200);
  const created = plans.body.find(
    (entry) => entry.carrier_name === DHMO_CARRIER && entry.name === planName,
  );
  assert.ok(created, `expected ${DHMO_CARRIER} ${planName} in /api/insurance-plans`);
  assert.equal(created.plan_kind, 'dhmo');
  assert.equal(created.monthly_capitation_cents, 2150);
});
