import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  ChartCommandResult,
  CreatedPersonPayload,
  InsurancePlanPayload,
  LedgerPayload,
  OfficeProviderPayload,
  ProcedureCodeCatalogPayload,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openChartAsClinician, pageJson, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-cob-order', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const CROWN = 'DEMO-CRN';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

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

async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<{ status: number; body: T }> {
  const response = await page.request(path, {
    method: init?.method ?? 'GET',
    headers: { cookie, 'content-type': 'application/json' },
    body: init?.body === undefined ? undefined : JSON.stringify(init.body),
  });
  return { status: response.status, body: (await response.json()) as T };
}

async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<{ status: number; body: T }> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
}

async function shownDate(): Promise<string> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return shown;
}

async function createPersonWithBirth(first: string, last: string, birthDate: string): Promise<string> {
  const response = await api<CreatedPersonPayload>('/api/people', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      first_name: first,
      last_name: last,
      birth_date: birthDate,
    },
  });
  assert.equal(response.status, 200);
  return response.body.person_id;
}

async function registerChild(first: string, last: string, guardianPersonId: string): Promise<RegisteredPatientPayload> {
  const body: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: (await liveBook(page)).office_id,
    person: { first_name: first, last_name: last, birth_date: '2018-05-10', mobile_phone: `555${digits(7)}` },
    responsible_person_id: guardianPersonId,
  };
  const response = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body });
  assert.equal(response.status, 201);
  return response.body;
}

async function plans(): Promise<InsurancePlanPayload[]> {
  const response = await api<InsurancePlanPayload[]>('/api/insurance-plans');
  assert.equal(response.status, 200);
  return response.body;
}

function planNamed(catalog: InsurancePlanPayload[], carrier: string, name: string): InsurancePlanPayload {
  const plan = catalog.find((entry) => entry.carrier_name === carrier && entry.name === name);
  assert.ok(plan, `no ${carrier} ${name} plan in the demo`);
  return plan;
}

function planLabel(plan: InsurancePlanPayload): string {
  return `${plan.carrier_name} · ${plan.name}`;
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function chooseStep(title: string, key: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await page.press(key);
}

async function openOrderStepForChildPlan(
  plan: InsurancePlanPayload,
  subscriberFirst: string,
  memberId: string,
): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'i']);
  await typeStep('Insurance plan', planLabel(plan));
  await chooseStep('Subscriber', 'f');
  await typeStep('Find a person', subscriberFirst);
  await chooseStep('Person', '1');
  await chooseStep('Relationship to the subscriber', 'c');
  await typeStep('Member id (Enter to skip)', memberId);
  await typeStep('Group number (Enter to skip)', '');
  await typeStep('Effective from', 'today');
  await expect(page.getByTestId('menu-title')).toHaveText('Order');
}

test('W5-10 birthday rule suggests moving father plan to Secondary when mother has earlier birthday, and shows Primary and Secondary on Estimate and Claim', async () => {
  await signIn(page);
  const last = letters(8);
  const fatherFirst = letters(7);
  const motherFirst = letters(7);
  const childFirst = letters(7);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const fatherId = await createPersonWithBirth(fatherFirst, last, '1979-08-02');
  const motherId = await createPersonWithBirth(motherFirst, last, '1985-03-14');
  const child = await registerChild(childFirst, last, motherId);
  const catalog = await plans();
  const aetna = planNamed(catalog, 'Aetna', 'PPO');
  const delta = planNamed(catalog, 'Delta', 'PPO');
  await makeCurrent(child.patient_id);
  await page.startKeyboardOnly();

  await openOrderStepForChildPlan(aetna, fatherFirst, 'FAT-100');
  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  await openOrderStepForChildPlan(delta, motherFirst, 'MOM-200');
  const demoteRow = page.getByTestId('menu-row-primary-demote');
  await expect(demoteRow).toHaveClass(/hi/);
  await expect(demoteRow).toContainText('Primary (move Aetna · PPO to Secondary)');
  await expect(demoteRow).toContainText('Suggested — birthday rule');
  await expect(page.getByTestId('menu-row-secondary')).toContainText('Secondary');
  await expect(page.getByTestId('menu-row-primary')).toContainText('Primary (end Aetna · PPO)');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  const stored = (await api<RegistrationPayload>(`/api/patients/${child.patient_id}/registration`)).body;
  assert.deepEqual(
    stored.coverage.map((row) => [row.ordinal, row.carrier_name, row.plan_name, row.member_id]),
    [
      ['primary', 'Delta', 'PPO', 'MOM-200'],
      ['secondary', 'Aetna', 'PPO', 'FAT-100'],
    ],
  );

  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const providersResponse = await asUser<OfficeProviderPayload[]>(
    clinician,
    `/api/providers?office_id=${encodeURIComponent(officeId)}`,
  );
  assert.equal(providersResponse.status, 200);
  const dentist = providersResponse.body.find((entry) => entry.provider_role === 'dentist') ?? providersResponse.body[0];
  assert.ok(dentist);
  const catalogResponse = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${child.chart_id}/procedure-codes`,
  );
  assert.equal(catalogResponse.status, 200);
  const crownCode = catalogResponse.body.codes.find((entry) => entry.code === CROWN);
  assert.ok(crownCode);
  const planned = await asUser<ChartCommandResult>(clinician, `/api/charts/${child.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'plan_items',
          items: [
            {
              procedure_code_id: crownCode.id,
              target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
              phase: 1,
              material: null,
              alloy: null,
            },
          ],
        },
      ],
    },
  });
  assert.equal(planned.status, 200, JSON.stringify(planned.body));

  await openChartAsClinician(page, childFirst);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  assert.deepEqual(await page.getByTestId('estimate-coverage').allTextContents(), [
    'Primary · Delta · PPO · Member MOM-200 · Not verified',
    'Secondary · Aetna · PPO · Member FAT-100 · Out of network · Not verified',
  ]);
  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  const completed = await asUser<ChartCommandResult>(clinician, `/api/charts/${child.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_completed_procedure',
          input: {
            chart_id: child.chart_id,
            procedure_code_id: crownCode.id,
            service_date: today,
            provider_id: dentist.id,
            office_id: officeId,
            target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(completed.status, 200, JSON.stringify(completed.body));
  const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${child.patient_id}/ledger`);
  assert.equal(ledger.status, 200);
  const charged = await asUser<unknown>(billing, `/api/patients/${child.patient_id}/charges`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      procedure_ids: ledger.body.uncharged.map((entry) => entry.procedure_id),
    },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));

  await page.signInAs(DEMO_USERS.billing);
  await makeCurrent(child.patient_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await expect(page.getByTestId('claim-summary')).toContainText('Primary · Delta · PPO · Created');
});

test('W5-10 Medicaid last suggests Secondary for Illinois Medicaid even when its subscriber has an earlier birthday', async () => {
  await signIn(page);
  const last = letters(8);
  const fatherFirst = letters(7);
  const motherFirst = letters(7);
  const childFirst = letters(7);
  const today = await shownDate();
  const fatherId = await createPersonWithBirth(fatherFirst, last, '1985-08-02');
  const motherId = await createPersonWithBirth(motherFirst, last, '1979-03-14');
  const child = await registerChild(childFirst, last, motherId);
  const catalog = await plans();
  const delta = planNamed(catalog, 'Delta', 'PPO');
  const medicaid = planNamed(catalog, 'Illinois Medicaid', 'Dental');
  assert.equal(medicaid.is_medicaid, true);
  assert.equal(delta.is_medicaid, false);

  const primaryAdded = await api(`/api/patients/${child.patient_id}/coverage`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: delta.insurance_plan_id,
      subscriber_person_id: fatherId,
      subscriber_relationship: 'child',
      member_id: 'COMM-100',
      ordinal: 'primary',
      effective_from: today,
    },
  });
  assert.equal(primaryAdded.status, 200);

  await makeCurrent(child.patient_id);
  await page.startKeyboardOnly();
  await openOrderStepForChildPlan(medicaid, motherFirst, 'MED-300');
  const secondaryRow = page.getByTestId('menu-row-secondary');
  await expect(secondaryRow).toHaveClass(/hi/);
  await expect(secondaryRow).toContainText('Secondary');
  await expect(secondaryRow).toContainText('Suggested — Medicaid is always last');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  const orders = await page.locator('[data-testid="coverage-row"] [data-field="order"]').allTextContents();
  const planNames = await page.locator('[data-testid="coverage-row"] [data-field="plan"]').allTextContents();
  assert.deepEqual(orders, ['Primary', 'Secondary']);
  assert.deepEqual(planNames, ['Delta · PPO', 'Illinois Medicaid · Dental']);
});
