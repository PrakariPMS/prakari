import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ChartSummaryPayload,
  ClaimPayload,
  CoverageAddedPayload,
  ImportedRemittancesPayload,
  InsurancePlanPayload,
  LedgerPayload,
  PatientClaimsPayload,
  PostEobRequest,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  RegistrationPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { NO_VALUE } from '../src/lib/menu/ledger.ts';
import { localDateOf } from '../src/lib/menu/notes.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, delay, openDayBook, pageJson, signIn } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, settledPostsTo as settledPostsOf, typeIntoFocused, untilRequestsSettle, visitAllowing } from './keyboard.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-claims', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const ADULT_BIRTH = '1984-03-09';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const MEMBER_ID = 'MB-5521907';
const GROUP_NUMBER = 'GRP-4471';
const TREATING_NPI = '1234567890';
const BILLING_NPI = '0987654321';
const TAX_ID = '84-1234567';
const TERMS_NOTE = "The plan's deductible, coinsurance or annual max is not on file.";
const NO_SEEDS: Seed[] = [];

type Seed = { code: string; tooth: string; surfaces: string | null; daysAgo: number };
type Json<T> = { status: number; body: T };

const CROWN_THEN_BUILDUP: Seed[] = [
  { code: CROWN, tooth: '14', surfaces: null, daysAgo: 0 },
  { code: BUILDUP, tooth: '14', surfaces: 'MO', daysAgo: 0 },
];
const SAME_DAY: Seed[] = [CROWN_THEN_BUILDUP[1], CROWN_THEN_BUILDUP[0]];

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

function dollars(cents: number): string {
  return `$${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
}

function typedDollars(cents: number): string {
  return `${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
}

function shortDay(iso: string): string {
  return new Date(`${iso}T00:00:00Z`).toLocaleDateString('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' });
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

async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
}

async function shownDate(): Promise<string> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return shown;
}

async function patientWithClaims(
  seeds: Seed[],
  planName: { carrier: string; name: string } = { carrier: 'Delta', name: 'PPO' },
): Promise<RegisteredPatientPayload> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201);
  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  const plan = plans.body.find((entry) => entry.carrier_name === planName.carrier && entry.name === planName.name);
  assert.ok(plan, `no ${planName.carrier} ${planName.name} plan in the demo`);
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
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  if (seeds.length === 0) return registered.body;
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const commands = seeds.map((seed) => {
    const code = catalog.body.codes.find((entry) => entry.code === seed.code);
    assert.ok(code, `no ${seed.code} in the demo`);
    return {
      command: 'record_completed_procedure',
      input: {
        chart_id: registered.body.chart_id,
        procedure_code_id: code.id,
        service_date: shiftDate(today, -seed.daysAgo),
        provider_id: DENTIST_ID,
        office_id: officeId,
        target: { numbering_system: 'universal', tooth: seed.tooth, surfaces: seed.surfaces, region_kind: null, region: null },
        plan_item_id: null,
        material: null,
        alloy: null,
      },
    };
  });
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${registered.body.patient_id}/ledger`);
  const charged = await asUser<unknown>(billing, `/api/patients/${registered.body.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: ledger.body.uncharged.map((procedure) => procedure.procedure_id) },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  return registered.body;
}

async function createBody(cookie: string, patientId: string): Promise<{ idempotency_key: string; coverage_id: string; procedure_ids: string[] }> {
  const view = await asUser<PatientClaimsPayload>(cookie, `/api/patients/${patientId}/claims`);
  return {
    idempotency_key: crypto.randomUUID(),
    coverage_id: view.body.coverages[0].coverage_id,
    procedure_ids: view.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
  };
}

async function claimThroughApi(patientId: string): Promise<string> {
  const billing = await sessionFor(DEMO_USERS.billing);
  const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${patientId}/claims`, {
    method: 'POST',
    body: await createBody(billing, patientId),
  });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  return created.body.claim_id;
}

async function submitThroughApi(claimId: string): Promise<void> {
  const billing = await sessionFor(DEMO_USERS.billing);
  const submitted = await asUser<unknown>(billing, `/api/claims/${claimId}/submit`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
}

async function liveClaims(patientId: string): Promise<PatientClaimsPayload> {
  const response = await api<PatientClaimsPayload>(`/api/patients/${patientId}/claims`);
  assert.equal(response.status, 200);
  return response.body;
}

async function liveLedger(patientId: string): Promise<LedgerPayload> {
  const response = await api<LedgerPayload>(`/api/patients/${patientId}/ledger`);
  assert.equal(response.status, 200);
  return response.body;
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

async function openClaims(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
}

async function dropPermission(permission: string): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: permission }]);
}

async function signInBilling(): Promise<void> {
  await openDayBook(page, DEMO_USERS.billing);
}

async function postsTo(cursor: number, pattern: RegExp): Promise<FetchEntry[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && pattern.test(entry.url) && entry.done);
}

function bodyOf<T>(entry: FetchEntry): T {
  return JSON.parse(entry.requestBody) as T;
}

function settledPostsTo(cursor: number, pattern: RegExp, count: number): Promise<FetchEntry[]> {
  return settledPostsOf(page, cursor, pattern, count);
}

async function requested(cursor: number, path: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path))) return;
    await delay(50);
  }
  throw new Error(`${path} was never requested`);
}

async function fieldsOf(rowTestId: string, fields: string[]): Promise<string[][]> {
  const columns = await Promise.all(
    fields.map((field) => page.locator(`[data-testid="${rowTestId}"] [data-field="${field}"]`).allTextContents()),
  );
  return columns[0].map((_, index) => columns.map((column) => column[index]));
}

async function createClaimByKeys(): Promise<void> {
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
}

async function submitByKeys(): Promise<void> {
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
}

async function typeStep(title: string, text: string | null): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function acceptDefault(title: string, amount: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await expect(page.getByTestId('menu-step-echo')).toHaveText(`Press Enter for ${amount}.`);
  await page.press('Enter');
}

async function typeMoney(title: string, cents: number): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), typedDollars(cents));
  await expect(page.getByTestId('menu-step-echo')).toHaveText(dollars(cents));
  await page.press('Enter');
}

function lineTitle(claim: ClaimPayload, index: number): string {
  const line = claim.lines[index];
  return [line.code, line.tooth, line.surfaces].filter((part) => part !== null).join(' ');
}

async function patientPaysOnTheCrown(patientId: string, claim: ClaimPayload, cents: number): Promise<void> {
  const billing = await sessionFor(DEMO_USERS.billing);
  const crown = claim.lines.find((line) => line.code === CROWN);
  assert.ok(crown);
  const paid = await asUser<unknown>(billing, `/api/patients/${patientId}/receipts`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      tender: 'card',
      amount_cents: cents,
      allocations: [{ procedure_id: crown.procedure_id, amount_cents: cents }],
    },
  });
  assert.equal(paid.status, 200, JSON.stringify(paid.body));
}

function displacesSentence(cents: number): string {
  return `Delta is paying ${dollars(cents)} that the patient already paid on ${CROWN}. Move ${dollars(cents)} of the patient's payments to credit?`;
}

async function keyEob(claim: ClaimPayload, paidCents: number[], method: string): Promise<void> {
  await page.press('e');
  for (let index = 0; index < claim.lines.length; index += 1) {
    const title = lineTitle(claim, index);
    await typeStep(`${title} · Allowed`, null);
    await typeStep(`${title} · Write-off`, null);
    await typeStep(`${title} · Paid`, typedDollars(paidCents[index]));
    await typeStep(`${title} · Patient`, null);
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press(method);
  await expect(page.getByTestId('menu-title')).toContainText('Post EOB');
}

async function refuseByKeys(kind: 'r' | 'd', code: string, text: string, deadline: string | null): Promise<void> {
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Payer refused');
  await page.press(kind);
  await typeStep('Code', code);
  await typeStep('Reason as the payer wrote it', text);
  if (deadline !== null) await typeStep('Appeal deadline', deadline);
}

type KeyedLine = { paid: number; patient: number | null };

async function keyEobLines(claim: ClaimPayload, byCode: Record<string, KeyedLine>, method: string): Promise<void> {
  await page.press('e');
  for (let index = 0; index < claim.lines.length; index += 1) {
    const line = claim.lines[index];
    if (line.eob !== null && line.open_cents === 0) continue;
    const title = lineTitle(claim, index);
    const keyed = byCode[line.code];
    await typeStep(`${title} · Allowed`, null);
    await typeStep(`${title} · Write-off`, null);
    await typeStep(`${title} · Paid`, typedDollars(keyed.paid));
    await typeStep(`${title} · Patient`, keyed.patient === null ? null : typedDollars(keyed.patient));
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press(method);
}

async function claimOnTheCard(patientId: string): Promise<ClaimPayload> {
  const [claim] = (await liveClaims(patientId)).claims;
  return claim;
}

function openOf(claim: ClaimPayload): number {
  return claim.lines.reduce((sum, line) => sum + line.open_cents, 0);
}

type PostedLine = { allowed: number; paid: number; patient: number; open: number };

const BUILDUP_UNTOUCHED: PostedLine = { allowed: 28_500, paid: 0, patient: 0, open: 28_500 };
const BUILDUP_SETTLED: PostedLine = { allowed: 27_000, paid: 13_500, patient: 13_500, open: 0 };

async function partlyPaidClaim(buildupLine: PostedLine): Promise<{ patientId: string; claim: ClaimPayload }> {
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const billing = await sessionFor(DEMO_USERS.billing);
  const claim = await claimOnTheCard(patient.patient_id);
  const owed = (code: string) => claim.lines.find((line) => line.code === code);
  const crown = owed(CROWN);
  const buildup = owed(BUILDUP);
  assert.ok(crown && buildup);
  const posted = await asUser<unknown>(billing, `/api/claims/${claimId}/eob`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      office_id: (await liveBook(page)).office_id,
      method: 'check',
      lines: [
        { procedure_id: crown.procedure_id, allowed_cents: crown.allowed_cents, write_off_cents: crown.fee_cents - crown.allowed_cents, paid_cents: 40_000, patient_cents: 30_000, open_cents: 48_000 },
        {
          procedure_id: buildup.procedure_id,
          allowed_cents: buildupLine.allowed,
          write_off_cents: buildup.fee_cents - buildupLine.allowed,
          paid_cents: buildupLine.paid,
          patient_cents: buildupLine.patient,
          open_cents: buildupLine.open,
        },
      ],
    },
  });
  assert.equal(posted.status, 200, JSON.stringify(posted.body));
  return { patientId: patient.patient_id, claim: await claimOnTheCard(patient.patient_id) };
}

test('billing creates a claim from the completed procedures and the card shows tooth, surfaces, NPIs, tax id, place of service 11, member id and the allowed total', async () => {
  await signInBilling();
  const patient = await patientWithClaims(CROWN_THEN_BUILDUP);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();

  assert.deepEqual(await fieldsOf('claims-unclaimed-row', ['code', 'tooth', 'surfaces', 'provider', 'fee']), [
    [CROWN, '14', '—', 'Dr. Naomi Abernathy', '$1450.00'],
    [BUILDUP, '14', 'MO', 'Dr. Naomi Abernathy', '$350.00'],
  ]);
  await expect(page.getByTestId('claim-row')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await createClaimByKeys();

  const posts = await postsTo(cursor, /\/api\/patients\/[^/]+\/claims$/);
  assert.equal(posts.length, 1);
  const stored = (await liveClaims(patient.patient_id)).claims;
  assert.equal(stored.length, 1);
  const [claim] = stored;
  assert.deepEqual(bodyOf<{ procedure_ids: string[] }>(posts[0]).procedure_ids.sort(), claim.lines.map((line) => line.procedure_id).sort());
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(0);
  assert.equal(claim.fee_cents, 180_000);
  assert.equal(claim.allowed_cents, 146_500);
  await expect(page.getByTestId('claim-row')).toHaveCount(1);
  await expect(page.getByTestId('claim-row')).toHaveAttribute('data-highlighted', 'true');
  await expect(page.getByTestId('claim-summary')).toHaveText('Primary · Delta · PPO · Created · Fee $1800.00 · Allowed $1465.00');
  assert.deepEqual(await fieldsOf('claim-line', ['code', 'tooth', 'surfaces', 'provider', 'npi', 'fee', 'allowed']), [
    [CROWN, '14', '—', 'Dr. Naomi Abernathy', TREATING_NPI, '$1450.00', '$1180.00'],
    [BUILDUP, '14', 'MO', 'Dr. Naomi Abernathy', TREATING_NPI, '$350.00', '$285.00'],
  ]);
  await expect(page.getByTestId('claim-billing')).toHaveText(`Billing NPI ${BILLING_NPI} · Tax ID ${TAX_ID} · Place of service 11`);
  const subscriber = `${claim.identifiers.subscriber}`;
  await expect(page.getByTestId('claim-identifiers')).toHaveText(
    `Member ${MEMBER_ID} · Group ${GROUP_NUMBER} · Subscriber ${subscriber} (Self) · Claim no. ${claim.claim_id}`,
  );
  await expect(page.getByTestId('claim-extras')).toHaveCount(1);
  assert.equal(claim.billing.place_of_service, '11');
  assert.equal(claim.billing.billing_npi, BILLING_NPI);
  assert.equal(claim.billing.tax_id, TAX_ID);
  assert.equal(claim.identifiers.member_id, MEMBER_ID);
  assert.deepEqual(claim.allowed_actions, ['submit', 'attach', 'discard']);
});

test('a keyed EOB posts the write-off and insurance payment, closes the claim and the ledger shows patient owes 732.50', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  assert.equal(claim.status, 'submitted');
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');

  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const paid = claim.lines.map((line) => line.allowed_cents / 2);
  const cursor = await page.fetchCursor();
  await keyEob(claim, paid, 'k');
  await expect(page.getByTestId('menu-title')).toHaveText('Post EOB · Write-off $335.00 · Insurance $732.50 · Patient $732.50 · Check');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50.`,
  );

  const requests = await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/);
  assert.equal(requests.length, 1);
  const sent = bodyOf<PostEobRequest>(requests[0]);
  assert.equal(sent.method, 'check');
  assert.deepEqual(
    sent.lines.map((line) => [line.allowed_cents, line.write_off_cents, line.paid_cents, line.patient_cents]),
    claim.lines.map((line, index) => [
      line.allowed_cents,
      line.fee_cents - line.allowed_cents,
      paid[index],
      line.allowed_cents - paid[index],
    ]),
  );
  const closed = (await liveClaims(patient.patient_id)).claims[0];
  assert.equal(closed.status, 'closed');
  assert.deepEqual(closed.allowed_actions, ['unpost_payment']);
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
  assert.deepEqual(await fieldsOf('claim-line', ['eob']), [
    ['Allowed $285.00 · Write-off $65.00 · Paid $142.50 · Patient $142.50'],
    ['Allowed $1180.00 · Write-off $270.00 · Paid $590.00 · Patient $590.00'],
  ]);
  await expect(page.getByTestId('menu-row-claims.submit')).toHaveCount(0);

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $732.50 · Awaiting insurance $0.00 · Credit $0.00');
  const ledger = await liveLedger(patient.patient_id);
  assert.equal(ledger.patient_due_cents, 73_250);
  assert.equal(ledger.insurance_pending_cents, 0);
  assert.deepEqual(
    ledger.rows.filter((row) => row.kind === 'write_off' || row.kind === 'insurance_payment').map((row) => [row.kind, row.amount_cents]).sort(),
    [
      ['insurance_payment', 14_250],
      ['insurance_payment', 59_000],
      ['write_off', 27_000],
      ['write_off', 6_500],
    ].sort(),
  );
});

test('an EOB over what the patient already paid asks to move the excess to credit and reposts the figure the server gave', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  await patientPaysOnTheCrown(patient.patient_id, claim, 90_000);

  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const paid = claim.lines.map((line) => line.allowed_cents / 2);
  const cursor = await page.fetchCursor();
  await keyEob(claim, paid, 'k');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(displacesSentence(31_000));
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50 · $310.00 moved to patient credit.`,
  );

  const requests = await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/);
  assert.equal(requests.length, 2);
  const [refused, reposted] = requests.map((entry) => bodyOf<PostEobRequest>(entry));
  assert.equal(refused.confirmed_displaced_cents, undefined);
  assert.equal(reposted.confirmed_displaced_cents, 31_000);
  assert.notEqual(reposted.idempotency_key, refused.idempotency_key);
  assert.deepEqual(reposted.lines, refused.lines);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'closed');

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $142.50 · Awaiting insurance $0.00 · Credit $310.00');
  const ledger = await liveLedger(patient.patient_id);
  assert.equal(ledger.credit_cents, 31_000);
  assert.equal(ledger.patient_due_cents, 14_250);
});

test('a second refusal with a new figure shows the new sentence and posts only what the biller confirmed last', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  await patientPaysOnTheCrown(patient.patient_id, claim, 90_000);

  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const paid = claim.lines.map((line) => line.allowed_cents / 2);
  const cursor = await page.fetchCursor();
  await keyEob(claim, paid, 'k');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(displacesSentence(31_000));
  await patientPaysOnTheCrown(patient.patient_id, claim, 10_000);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(displacesSentence(41_000));
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 2);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'submitted');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50 · $410.00 moved to patient credit.`,
  );
  const sent = (await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).map((entry) => bodyOf<PostEobRequest>(entry).confirmed_displaced_cents);
  assert.deepEqual(sent, [undefined, 31_000, 41_000]);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, 41_000);
});

test('after Submit the ledger header reads awaiting insurance with the claim submitted date', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const posts = await postsTo(0, /\/api\/claims\/[^/]+\/submit$/);
  assert.equal(posts.length, 1);
  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  const ledger = await liveLedger(patient.patient_id);
  assert.equal(ledger.insurance_pending_cents, 180_000);
  await expect(page.getByTestId('ledger-header')).toContainText('Patient owes $0.00 · Awaiting insurance $1800.00 (claim submitted');
});

test('an EOB that pays more than the line is owed shows the server sentence and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  const before = await liveLedger(patient.patient_id);

  const cursor = await page.fetchCursor();
  await page.press('e');
  for (let index = 0; index < claim.lines.length; index += 1) {
    const title = lineTitle(claim, index);
    await typeStep(`${title} · Allowed`, null);
    await typeStep(`${title} · Write-off`, null);
    await typeStep(`${title} · Paid`, typedDollars(claim.lines[index].allowed_cents / 2));
    await typeStep(`${title} · Patient`, '99999.00');
  }
  await page.press('k');
  await page.press('Enter');

  const attempts = await settledPostsTo(cursor, /\/api\/claims\/[^/]+\/eob$/, 1);
  assert.equal(attempts.length, 1);
  assert.equal(attempts[0].status, 409);
  const billing = await sessionFor(DEMO_USERS.billing);
  const replayed = await asUser<{ error: string; message: string }>(billing, attempts[0].url.replace(/^https?:\/\/[^/]+/, ''), {
    method: 'POST',
    body: { ...bodyOf<PostEobRequest>(attempts[0]), idempotency_key: crypto.randomUUID() },
  });
  assert.equal(replayed.status, 409);
  assert.equal(replayed.body.error, 'eob_does_not_balance');
  assert.notEqual(replayed.body.message, replayed.body.error);
  await expect(page.getByTestId('registration-toast')).toHaveText(replayed.body.message);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  const after = await liveLedger(patient.patient_id);
  assert.deepEqual(after.rows, before.rows);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'submitted');
});

test('an EOB line whose allowed amount is below the amount paid shows the server sentence and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  const before = await liveLedger(patient.patient_id);

  const cursor = await page.fetchCursor();
  await page.press('e');
  for (let index = 0; index < claim.lines.length; index += 1) {
    const line = claim.lines[index];
    const title = lineTitle(claim, index);
    if (line.code === CROWN) {
      await typeMoney(`${title} · Allowed`, 40_404);
      await typeMoney(`${title} · Write-off`, 2_222);
      await typeMoney(`${title} · Paid`, 110_270);
      await acceptDefault(`${title} · Patient`, dollars(32_508));
    } else {
      await acceptDefault(`${title} · Allowed`, dollars(line.allowed_cents));
      await acceptDefault(`${title} · Write-off`, dollars(line.fee_cents - line.allowed_cents));
      await typeMoney(`${title} · Paid`, 14_250);
      await acceptDefault(`${title} · Patient`, dollars(14_250));
    }
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toHaveText(
    'Post EOB · Write-off $87.22 · Insurance $1245.20 · Patient $467.58 · Check',
  );
  await page.press('Enter');

  const attempts = await settledPostsTo(cursor, /\/api\/claims\/[^/]+\/eob$/, 1);
  assert.equal(attempts.length, 1);
  assert.equal(attempts[0].status, 409);
  const sent = bodyOf<PostEobRequest>(attempts[0]);
  const crownLine = claim.lines.find((entry) => entry.code === CROWN);
  assert.ok(crownLine);
  const sentCrown = sent.lines.find((line) => line.procedure_id === crownLine.procedure_id);
  assert.ok(sentCrown);
  assert.deepEqual(
    [sentCrown.allowed_cents, sentCrown.write_off_cents, sentCrown.paid_cents, sentCrown.patient_cents, sentCrown.open_cents],
    [40_404, 2_222, 110_270, 32_508, 0],
  );
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Line ${CROWN}: the allowed amount ($404.04) cannot be less than the amount paid ($1102.70).`,
  );
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');
  const after = await liveLedger(patient.patient_id);
  assert.deepEqual(after.rows, before.rows);
  const still = (await liveClaims(patient.patient_id)).claims[0];
  assert.equal(still.status, 'submitted');
  assert.deepEqual(still.lines.map((line) => line.eob), [null, null]);
});

test('the front desk sees New claim dimmed naming claim.prepare and posts nothing', async () => {
  await signIn(page);
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(2);
  const cursor = await page.fetchCursor();
  await page.press('n');
  const row = page.getByTestId('menu-row-claims.new');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs claim preparation access');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  assert.deepEqual(await postsTo(cursor, /\/claims$/), []);
  assert.equal((await liveClaims(patient.patient_id)).claims.length, 0);
});

test('the front desk sees Post EOB dimmed naming claim.adjudicate on a submitted claim', async () => {
  await signIn(page);
  const patient = await patientWithClaims(SAME_DAY);
  await submitThroughApi(await claimThroughApi(patient.patient_id));
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  await page.press('e');
  const row = page.getByTestId('menu-row-claims.eob');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs claim adjudication access');
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  assert.deepEqual(await postsTo(cursor, /\/eob$/), []);
});

test('rows follow the highlighted claim allowed actions and j and k move the highlight', async () => {
  await signInBilling();
  const patient = await patientWithClaims([
    { code: CROWN, tooth: '14', surfaces: null, daysAgo: 0 },
    { code: BUILDUP, tooth: '14', surfaces: 'MO', daysAgo: 3 },
  ]);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  assert.deepEqual(await page.getByTestId('claims-unclaimed-day').allTextContents(), [
    shortDay(shiftDate(await shownDate(), -3)),
    shortDay(await shownDate()),
  ]);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('2');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(1);
  await expect(page.getByTestId('claims-unclaimed-row').first()).toContainText(BUILDUP);
  const first = (await liveClaims(patient.patient_id)).claims[0];
  assert.deepEqual(first.lines.map((line) => line.code), [CROWN]);
  await submitByKeys();
  await createClaimByKeys();

  const claims = (await liveClaims(patient.patient_id)).claims;
  assert.equal(claims.length, 2);
  await expect(page.getByTestId('claim-row')).toHaveCount(2);
  await expect(page.getByTestId('claim-row').first()).toHaveAttribute('data-highlighted', 'true');
  assert.deepEqual(await page.getByTestId('claim-line').allTextContents().then((texts) => texts.map((text) => text.includes(claims[0].lines[0].code))), [true]);
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('j');
  await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
  assert.equal(await page.getByTestId('claim-row').first().attribute('data-highlighted'), 'false');
  assert.equal(claims[1].allowed_actions.includes('submit'), false);
  const cursor = await page.fetchCursor();
  await page.press('s');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/submit$/), []);
  await page.press('k');
  await expect(page.getByTestId('claim-row').first()).toHaveAttribute('data-highlighted', 'true');
});

test('a primary claim line with no known plan terms reads unknown with the terms sentence as its title', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  const card = await claimOnTheCard(patient.patient_id);
  assert.deepEqual(
    card.lines.map((line) => [line.expected_cents, line.expected_basis.kind]),
    [
      [null, 'unknown'],
      [null, 'unknown'],
    ],
  );
  assert.deepEqual(await fieldsOf('claim-line', ['expected']), [['unknown'], ['unknown']]);
  const marks = page.locator('[data-testid="claim-line"] [data-field="expected"] [data-testid="basis-mark"]');
  await expect(marks).toHaveCount(2);
  for (const index of [0, 1]) {
    assert.equal(await marks.nth(index).attribute('title'), `Unknown: ${TERMS_NOTE}`);
    assert.equal(await marks.nth(index).attribute('aria-label'), `Unknown: ${TERMS_NOTE}`);
  }
});

test('c closes a submitted claim after a confirm and posts the close once', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Close this claim without an explanation of benefits?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim closed.');
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/close$/)).length, 1);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'closed');
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
});

test('r rejects a submitted claim with the payer code and words and the card shows it Rejected with the refusal and no explanation of benefits', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const submitted = await claimOnTheCard(patient.patient_id);
  assert.equal(submitted.allowed_actions.includes('reject'), true);
  await expect(page.getByTestId('claim-status-note')).toHaveCount(0);

  const cursor = await page.fetchCursor();
  await refuseByKeys('r', 'A7', 'subscriber not found', null);
  await expect(page.getByTestId('menu-title')).toHaveText('Payer refused · Rejected · A7 · subscriber not found');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim rejected.');

  const posts = await postsTo(cursor, /\/api\/claims\/[^/]+\/(reject|deny)$/);
  assert.equal(posts.length, 1);
  assert.match(posts[0].url, /\/reject$/);
  const sent = bodyOf<{ idempotency_key: string; code: string; text: string }>(posts[0]);
  assert.deepEqual([sent.code, sent.text], ['A7', 'subscriber not found']);
  const rejected = await claimOnTheCard(patient.patient_id);
  assert.equal(rejected.status, 'rejected');
  assert.deepEqual(rejected.refusal, { kind: 'rejected', code: 'A7', text: 'subscriber not found', appeal_due_on: null });
  await expect(page.getByTestId('claim-summary')).toContainText('Rejected');
  await expect(page.getByTestId('claim-status-note')).toHaveText('Rejected at acknowledgment — never entered adjudication.');
  await expect(page.getByTestId('claim-refusal')).toHaveText('Rejected · A7 · subscriber not found');
  assert.deepEqual(await fieldsOf('claim-line', ['eob', 'open']), [
    [NO_VALUE, NO_VALUE],
    [NO_VALUE, NO_VALUE],
  ]);
  assert.equal(rejected.allowed_actions.includes('post_eob'), false);
  const before = await page.fetchCursor();
  await page.press('e');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  assert.deepEqual(await postsTo(before, /\/eob$/), []);
});

test('r denies a submitted claim with the payer code, words and appeal deadline and the card shows it Denied with the refusal', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const deadline = shiftDate(await shownDate(), 30);

  const cursor = await page.fetchCursor();
  await refuseByKeys('d', 'CO-16', 'documentation not submitted', deadline);
  await expect(page.getByTestId('menu-title')).toHaveText(`Payer refused · Denied · CO-16 · documentation not submitted · appeal by ${shortDay(deadline)}`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim denied.');

  const posts = await postsTo(cursor, /\/api\/claims\/[^/]+\/(reject|deny)$/);
  assert.equal(posts.length, 1);
  assert.match(posts[0].url, /\/deny$/);
  assert.deepEqual(bodyOf<{ code: string; text: string; appeal_due_on: string }>(posts[0]), {
    ...bodyOf<object>(posts[0]),
    code: 'CO-16',
    text: 'documentation not submitted',
    appeal_due_on: deadline,
  });
  const denied = await claimOnTheCard(patient.patient_id);
  assert.equal(denied.status, 'denied');
  assert.deepEqual(denied.refusal, { kind: 'denied', code: 'CO-16', text: 'documentation not submitted', appeal_due_on: deadline });
  await expect(page.getByTestId('claim-summary')).toContainText('Denied');
  await expect(page.getByTestId('claim-refusal')).toHaveText(`Denied · CO-16 · documentation not submitted · appeal by ${shortDay(deadline)}`);
  assert.equal(denied.allowed_actions.includes('post_eob'), true);
});

test('a on a submitted claim is refused as not allowed and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const cursor = await page.fetchCursor();
  await page.press('a');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/replace$/), []);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'submitted');
});

test('a replaces a denied claim after a confirm, highlights the corrected draft and links it to the denial', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const deadline = shiftDate(await shownDate(), 30);
  await refuseByKeys('d', 'CO-16', 'wrong tooth on the claim', deadline);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim denied.');
  const denied = await claimOnTheCard(patient.patient_id);
  assert.equal(denied.status, 'denied');
  assert.ok(denied.refused_on);

  const cursor = await page.fetchCursor();
  await page.press('a');
  await expect(page.getByTestId('menu-confirm').locator('p')).toHaveText('Replace this claim with a corrected one?');
  assert.deepEqual(await postsTo(cursor, /\/replace$/), []);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim replaced.');

  const oldRow = page.locator(`[data-testid="claim-row"][data-claim-id="${denied.claim_id}"]`);
  await expect(oldRow).toHaveAttribute('data-highlighted', 'false');
  await expect(page.getByTestId('claim-link')).toHaveText(`Replaces the claim denied ${shortDay(denied.refused_on)}`);
  const highlighted = page.locator('[data-testid="claim-row"][data-highlighted="true"]');
  await expect(highlighted).toHaveCount(1);
  const newId = await highlighted.attribute('data-claim-id');
  assert.ok(newId);
  assert.notEqual(newId, denied.claim_id);

  const posts = await postsTo(cursor, /\/api\/claims\/[^/]+\/replace$/);
  assert.equal(posts.length, 1);
  assert.equal(posts[0].url.endsWith(`/api/claims/${denied.claim_id}/replace`), true);
  const sent = bodyOf<Record<string, string>>(posts[0]);
  assert.deepEqual(Object.keys(sent), ['idempotency_key']);
  assert.equal(typeof sent.idempotency_key, 'string');
  assert.notEqual(sent.idempotency_key, '');

  const view = await liveClaims(patient.patient_id);
  const fresh = view.claims.find((claim) => claim.claim_id === newId);
  const closed = view.claims.find((claim) => claim.claim_id === denied.claim_id);
  assert.ok(fresh && closed);
  assert.equal(fresh.status, 'created');
  assert.equal(fresh.replaces_claim_id, denied.claim_id);
  assert.equal(fresh.follows_claim_id, null);
  assert.equal(fresh.submitted_at, null);
  assert.deepEqual(fresh.lines.map((line) => line.tooth), closed.lines.map((line) => line.tooth));
  assert.equal(closed.status, 'closed');
  assert.deepEqual(closed.refusal, denied.refusal);
  await expect(page.locator('[data-testid="claim-line"] [data-field="tooth"]').first()).toHaveText(fresh.lines[0].tooth ?? '');
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(0);

  await page.press('j');
  await expect(oldRow).toHaveAttribute('data-highlighted', 'true');
  await expect(page.getByTestId('claim-refusal')).toHaveText(
    `Denied · CO-16 · wrong tooth on the claim · appeal by ${shortDay(deadline)}`,
  );
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');

  await page.press('k');
  await expect(page.locator(`[data-testid="claim-row"][data-claim-id="${newId}"]`)).toHaveAttribute('data-highlighted', 'true');

  const ledgerRowsBefore = (await liveLedger(patient.patient_id)).rows.length;
  await openDayBook(page, DEMO_USERS.clinician);
  await makeCurrent(patient.patient_id);
  await openClaims();
  await expect(page.locator(`[data-testid="claim-row"][data-claim-id="${newId}"]`)).toHaveAttribute('data-highlighted', 'true');
  assert.deepEqual(fresh.lines.map((line) => line.code), [BUILDUP, CROWN]);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const fixCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Line to fix');
  await page.press('2');
  await expect(page.getByTestId('menu-title')).toHaveText(`Line 2 ${CROWN} · Field`);
  await page.press('t');
  await typeStep(`Line 2 ${CROWN} · Tooth`, '15');
  await typeStep(`Line 2 ${CROWN} · Reason for the correction`, 'Payer denied for wrong tooth');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Corrected Line 2 ${CROWN} for ${shownName}.`);
  await expect(page.locator('[data-testid="claim-line"] [data-field="tooth"]').first()).toHaveText('14');
  await expect(page.locator('[data-testid="claim-line"] [data-field="tooth"]').nth(1)).toHaveText('15');
  await page.press('j');
  await expect(oldRow).toHaveAttribute('data-highlighted', 'true');
  await expect(page.locator('[data-testid="claim-line"] [data-field="tooth"]').nth(1)).toHaveText('14');
  assert.deepEqual(await postsTo(fixCursor, /\/(charges|reverse|journal-entries)(\/|$)/), []);
  const fixPosts = await postsTo(fixCursor, /\/api\//);
  assert.equal(fixPosts.length, 1);
  assert.equal(fixPosts[0].url.endsWith(`/api/charts/${patient.chart_id}/commands`), true);
  const afterFix = await liveClaims(patient.patient_id);
  const fixedDraft = afterFix.claims.find((claim) => claim.claim_id === newId);
  const stillClosed = afterFix.claims.find((claim) => claim.claim_id === denied.claim_id);
  assert.equal(fixedDraft?.lines[0].tooth, '14');
  assert.equal(fixedDraft?.lines[1].tooth, '15');
  assert.equal(fixedDraft?.fee_cents, 180_000);
  assert.equal(stillClosed?.lines[1].tooth, '14');

  await signInBilling();
  await makeCurrent(patient.patient_id);
  assert.equal((await liveLedger(patient.patient_id)).rows.length, ledgerRowsBefore);
  await openClaims();
  await expect(page.locator(`[data-testid="claim-row"][data-claim-id="${newId}"]`)).toHaveAttribute('data-highlighted', 'true');
  await submitByKeys();
  const resubmitted = (await liveClaims(patient.patient_id)).claims.find((claim) => claim.claim_id === newId);
  assert.ok(resubmitted?.submitted_at);
  assert.equal(resubmitted.lines[1].tooth, '15');
  await expect(page.locator('[data-testid="claim-line"] [data-field="tooth"]').nth(1)).toHaveText('15');
  const day = localDateOf((await liveBook(page)).timezone, resubmitted.submitted_at);
  assert.equal(day, await shownDate());
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');
  await expect(page.getByTestId('claim-link')).toHaveText(`Replaces the claim denied ${shortDay(denied.refused_on)}`);

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes $0.00 · Awaiting insurance $1800.00 (claim submitted ${shortDay(day)}) · Credit $0.00`,
  );
});

test('f on a denied not yet replaced claim says to replace it first, and on a submitted or closed claim says nothing can be fixed', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const deadline = shiftDate(await shownDate(), 30);

  await openDayBook(page, DEMO_USERS.clinician);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');

  const submittedCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing on this claim can be fixed here.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  await expect(page.getByTestId('menu-row-claims.fix')).toHaveClass(/disabled/);
  await expect(page.getByTestId('menu-reason-claims.fix')).toHaveText('Nothing on this claim can be fixed here.');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(submittedCursor, /\/api\//), []);

  const billing = await sessionFor(DEMO_USERS.billing);
  const denied = await asUser<unknown>(billing, `/api/claims/${claimId}/deny`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), code: 'CO-16', text: 'wrong tooth on the claim', appeal_due_on: deadline },
  });
  assert.equal(denied.status, 200, JSON.stringify(denied.body));

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await openClaims();
  await expect(page.getByTestId('claim-summary')).toContainText('Denied');

  const deniedCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('registration-toast')).toHaveText('Replace the claim first, then fix the new draft.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  await expect(page.getByTestId('menu-row-claims.fix')).toHaveClass(/disabled/);
  await expect(page.getByTestId('menu-reason-claims.fix')).toHaveText('Replace the claim first, then fix the new draft.');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(deniedCursor, /\/api\//), []);

  const replaced = await asUser<{ claim_id: string }>(billing, `/api/claims/${claimId}/replace`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(replaced.status, 200, JSON.stringify(replaced.body));

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await openClaims();
  await page.press('j');
  const closedRow = page.locator(`[data-testid="claim-row"][data-claim-id="${claimId}"]`);
  await expect(closedRow).toHaveAttribute('data-highlighted', 'true');
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');

  const closedCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing on this claim can be fixed here.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  await expect(page.getByTestId('menu-row-claims.fix')).toHaveClass(/disabled/);
  await expect(page.getByTestId('menu-reason-claims.fix')).toHaveText('Nothing on this claim can be fixed here.');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(closedCursor, /\/api\//), []);
});

test('f changing the code of a charged draft line skips the line picker for one line and shows the server money-field refusal unchanged', async () => {
  await signInBilling();
  const patient = await patientWithClaims([CROWN_THEN_BUILDUP[0]]);
  const claimId = await claimThroughApi(patient.patient_id);

  await openDayBook(page, DEMO_USERS.clinician);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.locator(`[data-testid="claim-row"][data-claim-id="${claimId}"]`)).toHaveAttribute('data-highlighted', 'true');

  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText(`Line 1 ${CROWN} · Field`);
  await page.press('c');
  await typeStep(`Line 1 ${CROWN} · Code · Type the code`, BUILDUP);
  await typeStep(`Line 1 ${CROWN} · Reason for the correction`, 'Wrong code billed');

  const posts = await settledPostsTo(cursor, /\/api\/charts\/[^/]+\/commands$/, 1);
  assert.equal(posts.length, 1);
  assert.equal(posts[0].status, 409);
  await expect(page.getByTestId('registration-toast')).toHaveText(
    'That procedure has posted charges or payments, so only its tooth, surfaces, material or alloy can be corrected. Reverse the charge on the ledger to change its code, date, provider or office.',
  );
  await expect(page.locator('[data-testid="claim-line"] [data-field="code"]').first()).toHaveText(CROWN);
  const stored = (await liveClaims(patient.patient_id)).claims.find((claim) => claim.claim_id === claimId);
  assert.equal(stored?.lines[0].code, CROWN);
});

test('a denied claim shows on the Denials worklist opened by g w d with its patient, claim, reason code, words and appeal deadline', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const deadline = shiftDate(await shownDate(), 30);
  await refuseByKeys('d', 'CO-16', 'documentation not submitted', deadline);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim denied.');
  const claim = await claimOnTheCard(patient.patient_id);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const [first, last] = shownName.split(' ');
  await expect(page.getByTestId('claim-refusal')).toContainText('CO-16');

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('menu-row-denials')).toContainText('Denials');
  await page.press('d');
  await expect(page.getByTestId('report-title')).toHaveText('Denials');
  const row = page.locator(`[data-testid="report-row"][data-key="${claim.claim_id}"]`);
  await expect(row).toHaveCount(1);
  const cells = await row.locator('td').allTextContents();
  assert.equal(cells[0], `${last}, ${first}`);
  assert.equal(cells[1], claim.claim_id);
  assert.deepEqual(cells.slice(4, 8), ['Denied', 'Denied', 'CO-16', 'documentation not submitted']);
  assert.equal(cells[9], shortDay(deadline));
  assert.equal(cells[10], '30 days left');
});

test('f g r on the Denials worklist counts the denied claim under its reason code and Enter on that row lists the claim with patient, claim, reason and appeal deadline', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const deadline = shiftDate(await shownDate(), 30);
  await refuseByKeys('d', 'CO-97', 'benefit not covered under the plan', deadline);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim denied.');
  const claim = await claimOnTheCard(patient.patient_id);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const [first, last] = shownName.split(' ');

  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'g', 'w', 'd']);
  await expect(page.getByTestId('report-title')).toHaveText('Denials');
  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await expect(page.getByTestId('menu-row-reason')).toContainText('By reason');
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  const reads = (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/reports/denials')).map((entry) => entry.url.split('?')[1]);
  assert.deepEqual(reads, ['group_by=reason']);
  await expect(page.getByTestId('report-subtitle')).toHaveText('By reason');
  const reason = page.locator('[data-testid="report-row"][data-key="CO-97"]');
  await expect(reason).toHaveCount(1);
  assert.deepEqual(await reason.locator('td').allTextContents(), ['CO-97', '1']);

  while ((await page.locator('[data-testid="report-row"][data-highlighted="true"]').attribute('data-key')) !== 'CO-97') await page.press('j');
  await page.press('Enter');
  await expect(page.getByTestId('report-title')).toHaveText('Denials · CO-97');
  const line = page.locator(`[data-testid="report-row"][data-key="${claim.claim_id}"]`);
  await expect(line).toHaveCount(1);
  const cells = await line.locator('td').allTextContents();
  assert.equal(cells[0], `${last}, ${first}`);
  assert.equal(cells[1], claim.claim_id);
  assert.deepEqual(cells.slice(6, 8), ['CO-97', 'benefit not covered under the plan']);
  assert.equal(cells[9], shortDay(deadline));
  assert.equal(cells[11], '1');
  await page.press('Backspace');
  await expect(page.locator('[data-testid="report-row"][data-highlighted="true"]')).toHaveAttribute('data-key', 'CO-97');
  await page.press('f');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.locator(`[data-testid="report-row"][data-key="${claim.claim_id}"]`)).toHaveCount(1);
});

test('r on a draft claim is refused as not allowed and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  const draft = await claimOnTheCard(patient.patient_id);
  assert.equal(draft.allowed_actions.includes('reject') || draft.allowed_actions.includes('deny'), false);
  const cursor = await page.fetchCursor();
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/(reject|deny)$/), []);
});

test('a partial EOB leaves the rest open with the payer, the card shows Adjudicated with 765.00 open, and a second EOB for 765.00 closes it and leaves the patient owing 300.00', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const claim = await claimOnTheCard(patient.patient_id);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();

  const cursor = await page.fetchCursor();
  await keyEobLines(claim, { [CROWN]: { paid: 40_000, patient: 30_000 }, [BUILDUP]: { paid: 0, patient: 0 } }, 'k');
  await expect(page.getByTestId('menu-title')).toHaveText('Post EOB · Write-off $335.00 · Insurance $400.00 · Patient $300.00 · Left open $765.00 · Check');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted EOB for ${shownName}: write-off $335.00, insurance $400.00, patient $300.00.`);

  const first = bodyOf<PostEobRequest>((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/))[0]);
  assert.deepEqual(
    first.lines.map((line) => [line.procedure_id, line.paid_cents, line.patient_cents, line.open_cents]),
    claim.lines.map((line) => (line.code === CROWN ? [line.procedure_id, 40_000, 30_000, 48_000] : [line.procedure_id, 0, 0, 28_500])),
  );
  const partly = await claimOnTheCard(patient.patient_id);
  assert.equal(partly.status, 'adjudicated');
  assert.equal(openOf(partly), 76_500);
  assert.equal(partly.allowed_actions.includes('post_eob'), true);
  await expect(page.getByTestId('claim-summary')).toContainText('Adjudicated');
  await expect(page.getByTestId('claim-summary')).toContainText('Open $765.00');
  assert.deepEqual(
    await fieldsOf('claim-line', ['open']),
    partly.lines.map((line) => [dollars(line.open_cents)]),
  );

  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toContainText('Patient owes $300.00 · Awaiting insurance $765.00');
  const middle = await liveLedger(patient.patient_id);
  assert.deepEqual([middle.patient_due_cents, middle.insurance_pending_cents], [30_000, 76_500]);
  await page.press('Escape');
  await openClaims();

  const second = await page.fetchCursor();
  await keyEobLines(
    partly,
    { [CROWN]: { paid: 48_000, patient: null }, [BUILDUP]: { paid: 28_500, patient: null } },
    'k',
  );
  await expect(page.getByTestId('menu-title')).toHaveText('Post EOB · Write-off $0.00 · Insurance $765.00 · Patient $0.00 · Check');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText('insurance $765.00');
  const further = bodyOf<PostEobRequest>((await postsTo(second, /\/api\/claims\/[^/]+\/eob$/))[0]);
  assert.deepEqual(
    further.lines.map((line) => [line.procedure_id, line.allowed_cents, line.write_off_cents, line.paid_cents, line.patient_cents, line.open_cents]),
    partly.lines.map((line) => [line.procedure_id, line.eob?.allowed, 0, line.open_cents, 0, 0]),
  );
  const closed = await claimOnTheCard(patient.patient_id);
  assert.equal(closed.status, 'closed');
  assert.equal(openOf(closed), 0);
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');

  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $300.00 · Awaiting insurance $0.00 · Credit $0.00');
  const ledger = await liveLedger(patient.patient_id);
  assert.deepEqual([ledger.patient_due_cents, ledger.insurance_pending_cents], [30_000, 0]);
  const paidRows = ledger.rows.filter((row) => row.kind === 'insurance_payment').map((row) => row.amount_cents);
  assert.equal(paidRows.reduce((sum, cents) => sum + cents, 0), 116_500);
});

test('a further EOB on a line with nothing open asks only about the open line and sends the settled line as zeros with the allowed amount the payer gave', async () => {
  await signInBilling();
  const { patientId, claim } = await partlyPaidClaim(BUILDUP_SETTLED);
  const buildup = claim.lines.find((line) => line.code === BUILDUP);
  assert.ok(buildup);
  assert.deepEqual([buildup.allowed_cents, buildup.eob?.allowed, buildup.open_cents], [28_500, 27_000, 0]);
  await makeCurrent(patientId);
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  await keyEobLines(claim, { [CROWN]: { paid: 48_000, patient: null } }, 'k');
  await expect(page.getByTestId('menu-title')).toHaveText('Post EOB · Write-off $0.00 · Insurance $480.00 · Patient $0.00 · Check');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText('insurance $480.00');
  const sent = bodyOf<PostEobRequest>((await postsTo(cursor, /\/eob$/))[0]);
  assert.deepEqual(sent.lines.find((line) => line.procedure_id === buildup.procedure_id), {
    procedure_id: buildup.procedure_id,
    allowed_cents: 27_000,
    write_off_cents: 0,
    paid_cents: 0,
    patient_cents: 0,
    open_cents: 0,
  });
  const closed = await claimOnTheCard(patientId);
  assert.equal(closed.status, 'closed');
  assert.deepEqual(closed.lines.find((line) => line.code === BUILDUP)?.eob, buildup.eob);
});

test('c on a claim with an amount open asks to close with the unpaid amount naming the carrier and the unpaid amount becomes the patients', async () => {
  await signInBilling();
  const { patientId } = await partlyPaidClaim(BUILDUP_UNTOUCHED);
  await makeCurrent(patientId);
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText("Close with $765.00 unpaid by Delta? It becomes the patient's.");
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim closed.');
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/close$/)).length, 1);
  const ledger = await liveLedger(patientId);
  assert.deepEqual([ledger.patient_due_cents, ledger.insurance_pending_cents], [106_500, 0]);
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
  await expect(page.getByTestId('claim-summary')).not.toContainText('Open');
});

test('d discards a draft claim after a confirm and the procedures are back under Not yet claimed', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await page.press('d');
  await expect(page.getByTestId('menu-confirm')).toContainText('Discard this draft claim? Its procedures go back to Not yet claimed.');
  assert.deepEqual(await postsTo(cursor, /\/discard$/), []);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim discarded.');
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/discard$/)).length, 1);
  await expect(page.getByTestId('claim-summary')).toContainText('Discarded');
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(2);
  const live = await liveClaims(patient.patient_id);
  assert.equal(live.claims[0].status, 'discarded');
  assert.equal(live.unclaimed.flatMap((day) => day.procedures).length, 2);
});

test('the dentist sees Discard dimmed naming claim.prepare and posts nothing', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  const patient = await patientWithClaims(SAME_DAY);
  await claimThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  await page.press('d');
  const row = page.getByTestId('menu-row-claims.discard');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs claim preparation access');
  await page.press('d');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  assert.deepEqual(await postsTo(cursor, /\/discard$/), []);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'created');
});

test('d on a submitted claim is refused as not allowed and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await submitThroughApi(await claimThroughApi(patient.patient_id));
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');
  const cursor = await page.fetchCursor();
  await page.press('d');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/discard$/), []);
  assert.equal((await liveClaims(patient.patient_id)).claims[0].status, 'submitted');
});

test('a refused claim shows the message the server sent and the card stays as it was', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const message = 'That procedure is already on an open claim.';
  await page.setFetchRules([
    { urlIncludes: '/claims', method: 'POST', respond: { status: 409, body: { error: 'procedure_on_active_claim', message } } },
  ]);
  await page.reload();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(message);
  await expect(page.getByTestId('claims-unclaimed-row')).toHaveCount(2);
  await expect(page.getByTestId('claims-card')).toBeVisible();
});

test('N with nothing to claim says so and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(NO_SEEDS);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  await page.press('n');
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing to claim.');
  assert.deepEqual(await postsTo(cursor, /\/claims$/), []);
});

test('keys pressed while the claims card is open change nothing behind it, and Escape closes it', async () => {
  await signIn(page);
  const patient = await patientWithClaims(NO_SEEDS);
  await makeCurrent(patient.patient_id);
  const date = await shownDate();
  await page.startKeyboardOnly();
  await openClaims();
  const cursor = await page.fetchCursor();
  for (const key of [']', '[', 'u', 'Control+Space', '/', 'g', 'x', 'Enter', 'r', 'ArrowLeft']) {
    await page.press(key);
  }
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patient.patient_id);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', date);
  const after = (await page.fetchLog()).slice(cursor);
  assert.deepEqual(
    after.filter((entry) => entry.method !== 'GET' || entry.url.includes('/claims')),
    [],
  );
  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await page.press('j');
  assert.notEqual(await page.getByTestId('current-patient').attribute('data-patient-id'), patient.patient_id);
});

test('Ctrl-Z with the claims card open undoes nothing behind it and undoes the check-out once Esc closed the card', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'any');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'o']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await openClaims();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await delay(500);
  assert.deepEqual(await undoPostsSince(cursor), []);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await page.press('Escape');
  await page.pressUndo();
  await waitForFetch(page, cursor, '/undo', 'POST');
  assert.equal((await undoPostsSince(cursor)).length, 1);
});

async function undoPostsSince(cursor: number): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((item) => item.method === 'POST' && (item.url.endsWith('/undo') || item.requestBody.includes('"undo"')))
    .map((item) => item.url);
}

test('p m is dimmed naming claim.view without the permission and reads nothing', async () => {
  await signIn(page);
  const patient = await patientWithClaims(NO_SEEDS);
  await dropPermission('claim.view');
  await signIn(page);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  const listed = page.getByTestId('menu-row-patient.claims');
  await expect(listed).toHaveClass(/dimmed/);
  await expect(listed).toContainText('Needs claims viewing access');
  await page.press('m');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/claims')),
    [],
  );
});

test('p m is disabled with the reason until a patient is current', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-reason-patient.claims')).toHaveText('Find a patient first');
  await page.press('m');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/claims')),
    [],
  );
});

test('a claims read that lands after another patient became current opens no card', async () => {
  await signIn(page);
  const first = await patientWithClaims(SAME_DAY);
  const second = await patientWithClaims(NO_SEEDS);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/claims`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
  await page.releaseHold();
  await waitForFetch(page, cursor, `/api/patients/${first.patient_id}/claims`);
  await delay(500);
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
});

test('an EOB that lands after Esc closed the card says what was posted and the card stays closed', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  const [claim] = (await liveClaims(patient.patient_id)).claims;
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  await keyEob(claim, claim.lines.map((line) => line.allowed_cents / 2), 'e');
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/claims`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, `/api/patients/${patient.patient_id}/claims`);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(
        `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50.`,
    );
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    const requests = await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/);
    assert.equal(requests.length, 1);
    assert.equal(bodyOf<PostEobRequest>(requests[0]).method, 'eft');
  } finally {
    await page.releaseHold();
  }
});

async function listedUnderClaims(filter: string): Promise<string[]> {
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), filter);
  const paths = await page.getByTestId('key-binding').allTextContents().then((rows) => rows.length);
  const listed: string[] = [];
  for (let index = 0; index < paths; index += 1) {
    listed.push((await page.getByTestId('key-binding').nth(index).attribute('data-path')) ?? '');
  }
  await page.press('Escape');
  return listed.filter((path) => path.startsWith('c '));
}

test('? lists the claims card rows by what the highlighted claim allows, including f on a draft and not on a submitted claim', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  assert.deepEqual(await listedUnderClaims('claims'), ['c n', 'c t', 'c s', 'c d', 'c f']);
  await page.press('Escape');
  await submitThroughApi(claimId);
  await openClaims();
  assert.deepEqual(await listedUnderClaims('claims'), ['c n', 'c e', 'c c', 'c r']);
});

test('a claim that posts but whose card refresh fails still says it was submitted and that the card is stale', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.setFetchRules([
    { urlIncludes: `/api/patients/${patient.patient_id}/claims`, method: 'GET', respond: { status: 500, body: { error: 'boom' } } },
  ]);
  const cursor = await page.fetchCursor();
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText('Submit to');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted. The card could not be refreshed.');
  assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/submit$/)).length, 1);
  await page.setFetchRules([]);
  const stored = (await liveClaims(patient.patient_id)).claims.find((claim) => claim.claim_id === claimId);
  assert.equal(stored?.status, 'submitted');
});

test('a reopened claims card for another patient takes keys at once while the close started on the closed card is unanswered, and that close still says so once it lands without refreshing the card', async () => {
  await signInBilling();
  const first = await patientWithClaims(SAME_DAY);
  const second = await patientWithClaims(SAME_DAY);
  await submitThroughApi(await claimThroughApi(second.patient_id));
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await createClaimByKeys();
  await submitByKeys();
  await page.setFetchRules([{ urlIncludes: '/close', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Close this claim without an explanation of benefits?');
    await page.press('Enter');
    await requested(cursor, '/close');
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await openClaims();
    await page.press('?');
    await expect(page.getByTestId('key-list')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('key-list')).toHaveCount(0);
    const released = await page.fetchCursor();
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim closed.');
    assert.deepEqual((await page.fetchLog()).slice(released).filter((entry) => entry.url.endsWith('/claims')), []);
    await expect(page.getByTestId('claim-summary')).not.toContainText('Closed');
    await expect(page.getByTestId('claims-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

const CLAIMS_UNAVAILABLE = 'The claims could not be read.';

function claimsReadFails(patientId: string) {
  return {
    urlIncludes: `/api/patients/${patientId}/claims`,
    method: 'GET',
    respond: { status: 500, body: { error: 'claims_unavailable', message: CLAIMS_UNAVAILABLE } },
  };
}

async function openFromKeyList(name: string, path: string): Promise<void> {
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), name);
  await expect(page.getByTestId('key-binding').first()).toHaveAttribute('data-path', path);
  await page.press('Enter');
}

async function untilReadsDone(cursor: number, path: string, count: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const done = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(path) && entry.done);
    if (done.length >= count) break;
    await delay(50);
  }
  await untilRequestsSettle(page);
  await page.evalScript('new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
}

async function claimPerDayThroughApi(patientId: string): Promise<void> {
  const billing = await sessionFor(DEMO_USERS.billing);
  const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patientId}/claims`);
  for (const day of view.body.unclaimed) {
    const created = await asUser<unknown>(billing, `/api/patients/${patientId}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: view.body.coverages[0].coverage_id,
        procedure_ids: day.procedures.map((procedure) => procedure.procedure_id),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
  }
}

const TWO_DAYS: Seed[] = [
  { code: CROWN, tooth: '14', surfaces: null, daysAgo: 0 },
  { code: BUILDUP, tooth: '14', surfaces: 'MO', daysAgo: 3 },
];

test('a claims read that fails says why, opens no card and gives the keys back to the screen', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await page.setFetchRules([claimsReadFails(patient.patient_id)]);
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('registration-toast')).toHaveText(CLAIMS_UNAVAILABLE);
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await page.press('j');
  assert.notEqual(await page.getByTestId('current-patient').attribute('data-patient-id'), patient.patient_id);
});

test('opening the claims card again from the key list re-reads it and highlights the first claim again', async () => {
  await signInBilling();
  const patient = await patientWithClaims(TWO_DAYS);
  await claimPerDayThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claim-row')).toHaveCount(2);
  await page.press('j');
  await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
  const cursor = await page.fetchCursor();
  await openFromKeyList('claims', 'p m');
  await requested(cursor, `/api/patients/${patient.patient_id}/claims`);
  await untilRequestsSettle(page);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claim-row').first()).toHaveAttribute('data-highlighted', 'true');
  await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'false');
});

test('a re-read of the open claims card that fails says why and keeps the card, its claims and its keys', async () => {
  await signInBilling();
  const patient = await patientWithClaims(TWO_DAYS);
  await claimPerDayThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claim-row')).toHaveCount(2);
  await page.setFetchRules([claimsReadFails(patient.patient_id)]);
  await openFromKeyList('claims', 'p m');
  await expect(page.getByTestId('registration-toast')).toHaveText(CLAIMS_UNAVAILABLE);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claim-row')).toHaveCount(2);
  await page.press('j');
  await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
});

test('keys other than Escape do nothing while a posted claim waits for the card to refresh, and the card takes them again once it has', async () => {
  await signInBilling();
  const patient = await patientWithClaims(TWO_DAYS);
  await claimPerDayThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.setFetchRules([{ urlIncludes: '/api/offices', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await submitWithoutWaiting();
    await requested(cursor, '/api/offices');
    const during = await page.fetchCursor();
    for (const key of ['j', 'ArrowDown', 'n', 's', 'e', 'c', 'r', 'd', '?']) await page.press(key);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('key-list')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByTestId('claim-row').first()).toHaveAttribute('data-highlighted', 'true');
    assert.deepEqual((await page.fetchLog()).slice(during), []);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
    await page.press('j');
    await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
  } finally {
    await page.releaseHold();
  }
});

async function submitWithoutWaiting(): Promise<void> {
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
  await page.press('Enter');
}

test('a claims read still unanswered when a second open has answered changes nothing when it lands', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([{ urlIncludes: claimsPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await requested(cursor, claimsPath);
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await expect(page.getByTestId('claim-row')).toHaveCount(0);
    await claimThroughApi(patient.patient_id);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 2);
    await expect(page.getByTestId('claim-row')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('keys that post do nothing while the open claims card re-reads, and post again once the read has answered', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([{ urlIncludes: claimsPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('claims', 'p m');
    await requested(cursor, claimsPath);
    const during = await page.fetchCursor();
    for (const key of ['n', 's', 'e', 'c', 'r', 'd', 'f']) {
      await page.press(key);
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
    }
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    assert.deepEqual((await page.fetchLog()).slice(during), []);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 1);
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Escape');
  } finally {
    await page.releaseHold();
  }
});

test('opening the claims card from the key list while the ledger card is open closes the ledger card for good', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await openFromKeyList('claims', 'p m');
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.press('j');
  assert.notEqual(await page.getByTestId('current-patient').attribute('data-patient-id'), patient.patient_id);
});

test('a failed claims read that lands after Esc closed the card leaves it closed and shows no toast', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([
    {
      urlIncludes: claimsPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(CLAIMS_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('claims', 'p m');
    await requested(cursor, claimsPath);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a failed claims read that lands after another patient became current opens no card and shows no toast', async () => {
  await signInBilling();
  const first = await patientWithClaims(SAME_DAY);
  const second = await patientWithClaims(NO_SEEDS);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  const claimsPath = `/api/patients/${first.patient_id}/claims`;
  await page.setFetchRules([
    {
      urlIncludes: claimsPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(CLAIMS_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await requested(cursor, claimsPath);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a held claims read that fails while the card stays open shows the error toast and keeps the card open', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([
    {
      urlIncludes: claimsPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(CLAIMS_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('claims', 'p m');
    await requested(cursor, claimsPath);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CLAIMS_UNAVAILABLE);
    await expect(page.getByTestId('claims-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

test('a 401 on the claims refresh after Esc closed the card does not sign out and still shows the post toast with card not refreshed', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await claimThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.evalScript('window.__pkClaimsNoReload = "kept"');
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([
    {
      urlIncludes: claimsPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: { status: 401, body: { error: 'unauthenticated', message: null } },
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await submitWithoutWaiting();
    await requested(cursor, claimsPath);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted. The card could not be refreshed.');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    assert.equal((await page.evalScript('window.__pkClaimsNoReload')).result, 'kept');
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a new claim whose pre-post claims read lands after the close button closed the card still opens the flow, posts and confirms', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await makeCurrent(patient.patient_id);
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await page.setFetchRules([{ urlIncludes: claimsPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('n');
    await requested(cursor, claimsPath);
    await page.locator('[data-testid="claims-card"] .close').click();
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    const posts = await postsTo(cursor, /\/api\/patients\/[^/]+\/claims$/);
    assert.equal(posts.length, 1);
    assert.equal(posts[0].url.endsWith(claimsPath), true);
    const stored = (await liveClaims(patient.patient_id)).claims;
    assert.equal(stored.length, 1);
  } finally {
    await page.releaseHold();
  }
});

const STALE_NOTICE =
  'This view could not refresh after your last change, so what it shows may be out of date. The next action refreshes it first without saving.';
const CARD_REREAD_TOAST = 'Refreshed. No changes were saved.';

test('a second e on a stale claims card after an EOB reads it again and posts no second EOB', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const claim = await claimOnTheCard(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  await keyEobLines(
    claim,
    { [CROWN]: { paid: 50_000, patient: 50_000 }, [BUILDUP]: { paid: 0, patient: 0 } },
    'k',
  );
  await expect(page.getByTestId('menu-title')).toContainText('Post EOB');
  await page.setFetchRules([claimsReadFails(patient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('registration-toast')).toContainText('The card could not be refreshed.');
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('card-stale')).toHaveAttribute('role', 'alert');
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
    await page.setFetchRules([]);
    const reread = await page.fetchCursor();
    await page.press('e');
    await untilReadsDone(reread, claimsPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('claim-summary')).toContainText('Adjudicated');
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
    await page.press('e');
    await expect(page.getByTestId('menu-title')).toContainText('Allowed');
    await page.press('Escape');
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a claims card reopened while its EOB post is unanswered is read only after the answer', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const claim = await claimOnTheCard(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  const eobPath = `/api/claims/${claimId}/eob`;
  const paid = claim.lines.map((line) => line.allowed_cents / 2);
  await keyEob(claim, paid, 'k');
  await page.setFetchRules([{ urlIncludes: eobPath, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, eobPath);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    const reopenCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('command-bar')).toHaveAttribute('data-working', 'true');
    await expect(page.getByTestId('menu-working')).toHaveText('Loading…');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(claimsPath)),
      [],
    );
    await page.releaseHold();
    await untilReadsDone(reopenCursor, claimsPath, 1);
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a ledger opened while an EOB post for the same patient is unanswered waits for the answer before reading', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const claim = await claimOnTheCard(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const eobPath = `/api/claims/${claimId}/eob`;
  const paid = claim.lines.map((line) => line.allowed_cents / 2);
  await keyEob(claim, paid, 'k');
  await page.setFetchRules([{ urlIncludes: eobPath, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, eobPath);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    const reopenCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('command-bar')).toHaveAttribute('data-working', 'true');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath)),
      [],
    );
    await page.releaseHold();
    await untilReadsDone(reopenCursor, ledgerPath, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $732.50 · Awaiting insurance $0.00 · Credit $0.00');
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/eob$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a 401 on the claims re-read keeps the confirmation, and the next posting key signs out', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  await claimThroughApi(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.evalScript('globalThis.__pkClaimsBefore401 = true');
  const claimsPath = `/api/patients/${patient.patient_id}/claims`;
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { urlIncludes: claimsPath, method: 'GET', respond: unauthenticated },
    { urlIncludes: '/api/session', method: 'GET', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await submitWithoutWaiting();
    await untilReadsDone(cursor, claimsPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted. The card could not be refreshed.');
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('card-stale')).toHaveAttribute('role', 'alert');
    await expect(page.getByTestId('claims-card')).toBeVisible();
    await expect(demoRole(page, 'Billing')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkClaimsBefore401 === true')).result, true);
    assert.equal((await postsTo(cursor, /\/api\/claims\/[^/]+\/submit$/)).length, 1);
    await page.press('s');
    await expect(demoRole(page, 'Billing')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkClaimsBefore401 === true')).result, false);
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.setFetchRules([]);
    await signInBilling();
    const stored = await liveClaims(patient.patient_id);
    assert.equal(stored.claims[0]?.status, 'submitted');
  } finally {
    await page.setFetchRules([]);
  }
});

const CROWN_FEE = 145_000;
const BUILDUP_FEE = 35_000;
const CROWN_ALLOWED = 118_000;
const BUILDUP_ALLOWED = 28_500;
const CROWN_EXPECTED = 59_000;
const BUILDUP_EXPECTED = 14_250;
const CROWN_WRITE_OFF = 27_000;
const BUILDUP_WRITE_OFF = 6_500;
const CROWN_PAID = 54_750;
const BUILDUP_PAID = 14_250;
const CROWN_PATIENT = 59_000;
const BUILDUP_PATIENT = 14_250;
const CLAIM_FEE = 180_000;
const CLAIM_ALLOWED = 146_500;
const WRITE_OFF = 33_500;
const PAID = 69_000;
const PATIENT_DUE = 73_250;
const EXPECTED = 73_250;
const SHORT = 4_250;
const CODES = `${BUILDUP}, ${CROWN}`;

test('an EOB paid under the expected amount leaves the claim adjudicated and lists that variance on the payer variance worklist', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY, { carrier: 'Delta', name: 'PPO 50' });
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await expect(page.getByTestId('claim-row')).toHaveCount(0);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await expect(page.locator('.row.hi .label')).toHaveText(`Delta · PPO 50 · primary · ${MEMBER_ID}`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO 50 on paper?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');

  const claim = await claimOnTheCard(patient.patient_id);
  assert.equal(claim.carrier, 'Delta');
  assert.equal(claim.plan, 'PPO 50');
  const crown = claim.lines.find((line) => line.code === CROWN);
  const buildup = claim.lines.find((line) => line.code === BUILDUP);
  assert.ok(crown && buildup);
  assert.equal(crown.fee_cents, CROWN_FEE);
  assert.equal(buildup.fee_cents, BUILDUP_FEE);
  assert.equal(crown.allowed_cents, CROWN_ALLOWED);
  assert.equal(buildup.allowed_cents, BUILDUP_ALLOWED);
  assert.equal(crown.expected_cents, CROWN_EXPECTED);
  assert.equal(buildup.expected_cents, BUILDUP_EXPECTED);
  assert.equal(crown.expected_basis.kind, 'estimate');
  assert.equal(buildup.expected_basis.kind, 'estimate');
  assert.equal(claim.fee_cents, CLAIM_FEE);
  assert.equal(claim.allowed_cents, CLAIM_ALLOWED);
  assert.deepEqual(
    [...claim.lines].sort((left, right) => left.line_number - right.line_number).map((line) => line.code),
    [BUILDUP, CROWN],
  );
  assert.deepEqual(await fieldsOf('claim-line', ['code', 'expected']), [
    [BUILDUP, dollars(BUILDUP_EXPECTED)],
    [CROWN, dollars(CROWN_EXPECTED)],
  ]);

  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const [first, last, rest] = shownName.split(' ');
  assert.equal(rest, undefined);
  assert.equal(shownName, `${first} ${last}`);
  await page.press('e');
  for (const line of claim.lines) {
    const title = lineTitle(claim, claim.lines.indexOf(line));
    if (line.code === BUILDUP) {
      await acceptDefault(`${title} · Allowed`, dollars(BUILDUP_ALLOWED));
      await acceptDefault(`${title} · Write-off`, dollars(BUILDUP_WRITE_OFF));
      await typeMoney(`${title} · Paid`, BUILDUP_PAID);
      await acceptDefault(`${title} · Patient`, dollars(BUILDUP_PATIENT));
    } else {
      assert.equal(line.code, CROWN);
      await acceptDefault(`${title} · Allowed`, dollars(CROWN_ALLOWED));
      await acceptDefault(`${title} · Write-off`, dollars(CROWN_WRITE_OFF));
      await typeMoney(`${title} · Paid`, CROWN_PAID);
      await acceptDefault(`${title} · Patient`, dollars(CROWN_PATIENT));
    }
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Post EOB · Write-off ${dollars(WRITE_OFF)} · Insurance ${dollars(PAID)} · Patient ${dollars(PATIENT_DUE)} · Left open ${dollars(SHORT)} · Check`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Posted EOB for ${shownName}: write-off ${dollars(WRITE_OFF)}, insurance ${dollars(PAID)}, patient ${dollars(PATIENT_DUE)}.`,
  );

  await expect(page.getByTestId('claim-summary')).toHaveText(
    `Primary · Delta · PPO 50 · Adjudicated · Fee ${dollars(CLAIM_FEE)} · Allowed ${dollars(CLAIM_ALLOWED)} · Open ${dollars(SHORT)}`,
  );
  assert.deepEqual(await fieldsOf('claim-line', ['code', 'fee', 'allowed', 'eob', 'open', 'expected']), [
    [
      BUILDUP,
      dollars(BUILDUP_FEE),
      dollars(BUILDUP_ALLOWED),
      `Allowed ${dollars(BUILDUP_ALLOWED)} · Write-off ${dollars(BUILDUP_WRITE_OFF)} · Paid ${dollars(BUILDUP_PAID)} · Patient ${dollars(BUILDUP_PATIENT)}`,
      '$0.00',
      dollars(BUILDUP_EXPECTED),
    ],
    [
      CROWN,
      dollars(CROWN_FEE),
      dollars(CROWN_ALLOWED),
      `Allowed ${dollars(CROWN_ALLOWED)} · Write-off ${dollars(CROWN_WRITE_OFF)} · Paid ${dollars(CROWN_PAID)} · Patient ${dollars(CROWN_PATIENT)}`,
      dollars(SHORT),
      dollars(CROWN_EXPECTED),
    ],
  ]);
  const stored = await claimOnTheCard(patient.patient_id);
  assert.equal(stored.status, 'adjudicated');
  assert.equal(openOf(stored), SHORT);
  const storedCrown = stored.lines.find((line) => line.code === CROWN);
  const storedBuildup = stored.lines.find((line) => line.code === BUILDUP);
  assert.ok(storedCrown && storedBuildup);
  assert.equal(storedCrown.expected_cents, CROWN_EXPECTED);
  assert.equal(storedBuildup.expected_cents, BUILDUP_EXPECTED);
  assert.equal(storedCrown.expected_basis.kind, 'estimate');
  assert.equal(storedBuildup.expected_basis.kind, 'estimate');

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('menu-row-payer_variance')).toContainText('Payer variance');
  await page.press('v');
  await expect(page.getByTestId('report-title')).toHaveText('Payer variance');
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), [
    'Patient',
    'Claim',
    'Carrier',
    'Plan',
    'Allowed schedule',
    'Codes',
    'Expected',
    'Paid',
    'Short',
  ]);
  const row = page.locator(`[data-testid="report-row"][data-key="${claim.claim_id}"]`);
  await expect(row).toHaveCount(1);
  await expect(row.locator('td[data-column="expected"]')).toHaveText(dollars(EXPECTED));
  assert.deepEqual(await row.locator('td').allTextContents(), [
    `${last}, ${first}`,
    claim.claim_id,
    'Delta',
    'PPO 50',
    'Delta PPO allowed',
    CODES,
    dollars(EXPECTED),
    dollars(PAID),
    dollars(SHORT),
  ]);
});

test('an acknowledged claim is shown as acknowledged, not approved with no EOB or ledger insurance payment, and a rejected claim states it never entered adjudication', async () => {
  await signInBilling();
  const today = await shownDate();
  const acknowledgedDay = shiftDate(today, -7);
  const rejectedPatient = await patientWithClaims(SAME_DAY);
  await submitThroughApi(await claimThroughApi(rejectedPatient.patient_id));
  await page.startKeyboardOnly();

  await page.press('/');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, menu.getByTestId('menu-filter'), 'Kovacs');
  const found = menu.locator('[data-testid^="menu-row-find."]:not([data-testid$=".provider-error"])');
  await expect(found).toHaveCount(1);
  await expect(found).toContainText('Cora Kovacs');
  await page.press('Enter');
  const patientId = await page.getByTestId('current-patient').attribute('data-patient-id');
  assert.ok(patientId);

  await page.press('m');
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claims-name')).toHaveText('Cora Kovacs');
  await expect(page.getByTestId('claim-row')).toHaveCount(1);
  await expect(page.getByTestId('claim-summary')).toHaveText(
    'Primary · Delta · PPO · Acknowledged, not approved · Fee $1450.00 · Allowed $1180.00',
  );
  await expect(page.getByTestId('claim-status-note')).toHaveText(
    'Acknowledged, not approved — no payment is expected or posted from acknowledgment alone.',
  );
  await expect(page.getByTestId('claim-refusal')).toHaveCount(0);
  assert.deepEqual(await fieldsOf('claim-line', ['code', 'tooth', 'fee', 'allowed', 'eob', 'open']), [
    [CROWN, '19', '$1450.00', '$1180.00', NO_VALUE, NO_VALUE],
  ]);

  const claimsData = await liveClaims(patientId);
  assert.equal(claimsData.claims.length, 1);
  const acknowledged = claimsData.claims[0];
  assert.equal(acknowledged.status, 'acknowledged');
  assert.ok(acknowledged.submitted_at);
  assert.equal(localDateOf('America/Chicago', acknowledged.submitted_at), acknowledgedDay);
  assert.equal(acknowledged.lines[0].eob, null);
  assert.equal(acknowledged.lines[0].open_cents, 0);

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-name')).toHaveText('Cora Kovacs');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes $0.00 · Awaiting insurance $1450.00 (claim submitted ${shortDay(acknowledgedDay)}) · Credit $0.00`,
  );
  await expect(page.getByTestId('ledger-row')).toHaveCount(1);
  await expect(page.getByTestId('ledger-row')).toHaveAttribute('data-kind', 'Charge');

  const ledger = await liveLedger(patientId);
  assert.equal(ledger.balance_cents, 145_000);
  assert.equal(ledger.patient_due_cents, 0);
  assert.equal(ledger.insurance_pending_cents, 145_000);
  assert.equal(ledger.write_off_pending_cents, 0);
  assert.equal(ledger.credit_cents, 0);
  assert.deepEqual(
    ledger.rows.map((entry) => [entry.kind, entry.amount_cents]),
    [['charge', 145_000]],
  );

  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);

  await page.press('/');
  await expect(menu.getByTestId('menu-title')).toHaveText('Find patient');
  const rejectedSubscriber = (await claimOnTheCard(rejectedPatient.patient_id)).identifiers.subscriber;
  await typeIntoFocused(page, menu.getByTestId('menu-filter'), rejectedSubscriber);
  const foundRejected = menu.locator('[data-testid^="menu-row-find."]:not([data-testid$=".provider-error"])');
  await expect(foundRejected).toHaveCount(1);
  await page.press('Enter');
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', rejectedPatient.patient_id);

  await page.press('m');
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claim-summary')).toHaveText('Primary · Delta · PPO · Submitted · Fee $1800.00 · Allowed $1465.00');
  await expect(page.getByTestId('claim-status-note')).toHaveCount(0);

  await refuseByKeys('r', 'A7', 'subscriber not found', null);
  await expect(page.getByTestId('menu-title')).toHaveText('Payer refused · Rejected · A7 · subscriber not found');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim rejected.');

  await expect(page.getByTestId('claim-summary')).toHaveText('Primary · Delta · PPO · Rejected · Fee $1800.00 · Allowed $1465.00');
  await expect(page.getByTestId('claim-status-note')).toHaveText('Rejected at acknowledgment — never entered adjudication.');
  await expect(page.getByTestId('claim-refusal')).toHaveText('Rejected · A7 · subscriber not found');
  assert.deepEqual(await fieldsOf('claim-line', ['eob', 'open']), [
    [NO_VALUE, NO_VALUE],
    [NO_VALUE, NO_VALUE],
  ]);

  const eobCursor = await page.fetchCursor();
  await page.press('e');
  await expect(page.getByTestId('registration-toast')).toHaveText('Not allowed for this claim now');
  assert.deepEqual(await postsTo(eobCursor, /\/eob$/), []);
});

const REMITTANCE_ISA = 'ISA*00*          *00*          *ZZ*EXDENTALPLAN   *ZZ*MAPLEDENTAL    *261120*0915*^*00501*000000101*0*P*:';
const MISSING_CLAIM = '01JD00000000000000000099ZZ';
const PAYER_ID = '1941234567';

function remittanceText(trace: string, totalCents: number, claims: string[][]): string {
  const body = [
    `BPR*I*${typedDollars(totalCents)}*C*${totalCents === 0 ? 'NON' : 'CHK'}************20261120`,
    `TRN*1*${trace}*${PAYER_ID}`,
    'N1*PR*DELTA DENTAL*XV*99999',
    ...claims.flat(),
  ];
  const lines = [
    REMITTANCE_ISA,
    'GS*HP*EXDENTALPLAN*MAPLEDENTAL*20261120*0915*101*X*005010X221A1',
    'ST*835*0001',
    ...body,
    `SE*${body.length + 2}*0001`,
    'GE*1*101',
    'IEA*1*000000101',
  ];
  return lines.map((line) => `${line}~`).join('');
}

function paidCrownClaim(claimId: string): string[] {
  return [
    `CLP*${claimId}*1*1800*732.5*732.5*12*EDP2026324000017*11*1`,
    'NM1*QC*1*LOVELACE*ADA****MI*XJ4400217',
    `SVC*AD:${CROWN}*1450*590**1`,
    'CAS*CO*45*270',
    'CAS*PR*2*590',
    'AMT*B6*1180',
    `SVC*AD:${BUILDUP}*350*142.5**1`,
    'CAS*CO*45*65',
    'CAS*PR*2*142.5',
    'AMT*B6*285',
  ];
}

function unmatchedClaim(): string[] {
  return [
    `CLP*${MISSING_CLAIM}*4*100*0***12*EDP2026324000019`,
    'NM1*QC*1*LOVELACE*ADA****MI*XJ4400217',
    `SVC*AD:${CROWN}*100*0`,
    'CAS*CO*45*100',
  ];
}

function deniedClaim(claimId: string): string[] {
  return [
    `CLP*${claimId}*4*1800*0***12*EDP2026324000018`,
    'NM1*QC*1*LOVELACE*ADA****MI*XJ4400217',
    `SVC*AD:${CROWN}*1450*0`,
    'CAS*CO*16*1450',
    'LQ*HE*N26',
    `SVC*AD:${BUILDUP}*350*0`,
    'CAS*CO*96*350',
  ];
}

function predeterminationClaim(requestId: string): string[] {
  return [
    `CLP*${requestId}*25*1800*0*732.5*12*PTE2026322000042`,
    'NM1*QC*1*LOVELACE*ADA****MI*XJ4400217',
    `SVC*AD:${CROWN}*1450*0`,
    'CAS*CO*45*270',
    'CAS*PR*2*590',
    'CAS*OA*101*590',
    'AMT*B6*1180',
    `SVC*AD:${BUILDUP}*350*0`,
    'CAS*CO*45*65',
    'CAS*PR*2*142.5',
    'CAS*OA*101*142.5',
    'AMT*B6*285',
  ];
}

async function importThroughApi(text: string): Promise<ImportedRemittancesPayload> {
  const imported = await api<ImportedRemittancesPayload>('/api/remittances', { method: 'POST', body: { text } });
  assert.equal(imported.status, 200, JSON.stringify(imported.body));
  return imported.body;
}

async function pasteRemittanceByKeys(text: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'i']);
  await expect(page.getByTestId('menu-title')).toHaveText('Paste the 835 remittance text');
  await page.run(['keyboard', 'inserttext', text]);
  await expect(page.getByTestId('menu-filter')).toHaveValue(text);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Post from this remittance');
}

const PRODUCING_POSTS = /\/api\/(claims\/[^/]+\/(eob|deny)|patients\/[^/]+\/predeterminations)$/;

test('g i imports the 835, Enter posts it, the claim is Closed and the ledger reads Patient owes $732.50 while the line with no claim stays by hand and posts nothing', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const text = remittanceText('TRACE-EOB', 73_250, [paidCrownClaim(claimId), unmatchedClaim()]);
  const read = await importThroughApi(text);
  const [paid, unmatched] = read.remittances[0].proposals;
  const name = paid.patient_name;
  assert.equal(paid.idempotency_key, `835:${PAYER_ID}:TRACE-EOB:1`);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();

  const cursor = await page.fetchCursor();
  await pasteRemittanceByKeys(text);
  await expect(page.getByTestId(`menu-row-${paid.idempotency_key}`)).toContainText(`${name} · Delta EOB · Paid $732.50 · Write-off $335.00 · Patient $732.50`);
  await expect(page.getByTestId(`menu-reason-${unmatched.idempotency_key}`)).toHaveText(`No claim matches ${MISSING_CLAIM}. Post it by hand.`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Post Delta EOB: paid $732.50, write-off $335.00, patient $732.50?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted EOB for ${name}: write-off $335.00, insurance $732.50, patient $732.50.`);

  await expect(page.getByTestId('menu-title')).toHaveText('Post from this remittance');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Post from this remittance');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  const posts = await postsTo(cursor, PRODUCING_POSTS);
  assert.equal(posts.length, 1);
  const sent = bodyOf<PostEobRequest>(posts[0]);
  assert.equal(sent.idempotency_key, paid.idempotency_key);
  assert.equal(sent.method, 'check');
  assert.deepEqual(
    sent.lines.map((line) => [line.allowed_cents, line.write_off_cents, line.paid_cents, line.patient_cents, line.open_cents, line.reason_codes]).sort(),
    [
      [118_000, 27_000, 59_000, 59_000, 0, ['CO-45', 'PR-2']],
      [28_500, 6_500, 14_250, 14_250, 0, ['CO-45', 'PR-2']],
    ].sort(),
  );
  assert.equal((await postsTo(cursor, /\/api\/remittances$/)).length, 1);

  const closed = (await liveClaims(patient.patient_id)).claims[0];
  assert.equal(closed.status, 'closed');
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
  await expect(page.getByTestId('claim-identifiers')).toContainText(`Claim no. ${claimId}`);
  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $732.50 · Awaiting insurance $0.00 · Credit $0.00');
  const ledger = await liveLedger(patient.patient_id);
  assert.equal(ledger.patient_due_cents, 73_250);
  assert.deepEqual(
    ledger.rows.filter((row) => row.kind === 'write_off' || row.kind === 'insurance_payment').map((row) => [row.kind, row.amount_cents]).sort(),
    [
      ['insurance_payment', 14_250],
      ['insurance_payment', 59_000],
      ['write_off', 27_000],
      ['write_off', 6_500],
    ].sort(),
  );
});

test('g i prefills a denial with the payer code and words, Enter accepts both, a typed appeal deadline and a confirm deny the claim', async () => {
  await signInBilling();
  const patient = await patientWithClaims(SAME_DAY);
  const claimId = await claimThroughApi(patient.patient_id);
  await submitThroughApi(claimId);
  const deadline = shiftDate(await shownDate(), 30);
  const text = remittanceText('TRACE-DENIAL', 0, [deniedClaim(claimId)]);
  const name = (await importThroughApi(text)).remittances[0].proposals[0].patient_name;
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pasteRemittanceByKeys(text);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Code');
  await expect(page.getByTestId('menu-filter')).toHaveValue('CO-16');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason as the payer wrote it');
  await expect(page.getByTestId('menu-filter')).toHaveValue('CO-16 $1450.00; CO-96 $350.00; remark N26');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Appeal deadline');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), deadline);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Payer denied · CO-16 · CO-16 $1450.00; CO-96 $350.00; remark N26 · appeal by ${shortDay(deadline)}`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Claim denied for ${name}.`);
  const posts = await postsTo(cursor, PRODUCING_POSTS);
  assert.equal(posts.length, 1);
  assert.deepEqual(bodyOf<object>(posts[0]), {
    idempotency_key: `835:${PAYER_ID}:TRACE-DENIAL:1`,
    code: 'CO-16',
    text: 'CO-16 $1450.00; CO-96 $350.00; remark N26',
    appeal_due_on: deadline,
  });
  const denied = (await liveClaims(patient.patient_id)).claims[0];
  assert.equal(denied.status, 'denied');
  assert.deepEqual(denied.refusal, { kind: 'denied', code: 'CO-16', text: 'CO-16 $1450.00; CO-96 $350.00; remark N26', appeal_due_on: deadline });
});

test('g i records a status 25 predetermination from the remittance and takes its request off the predeterminations worklist', async () => {
  await signInBilling();
  const patient = await patientWithClaims(NO_SEEDS);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${patient.chart_id}/procedure-codes`);
  const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
  assert.ok(crown);
  const planned = await asUser<ChartCommandResult>(clinician, `/api/charts/${patient.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'plan_items',
          items: [{ procedure_code_id: crown.id, phase: 1, target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null }, material: null, alloy: null }],
        },
      ],
    },
  });
  assert.equal(planned.status, 200, JSON.stringify(planned.body));
  const summary = await asUser<{ plan: { items: { plan_item_id: string }[] } | null }>(clinician, `/api/charts/${patient.chart_id}/summary`);
  const planItemId = summary.body.plan?.items[0]?.plan_item_id;
  assert.ok(planItemId);
  const requested = await asUser<{ request_id: string }>(billing, `/api/patients/${patient.patient_id}/predetermination-requests`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: (await liveClaims(patient.patient_id)).coverages[0].coverage_id,
      plan_item_ids: [planItemId],
      document_ids: [],
      narrative: 'Crown on 14',
    },
  });
  assert.equal(requested.status, 200, JSON.stringify(requested.body));
  const requestId = requested.body.request_id;
  const outstanding = async () => (await api<ReportPayload>('/api/reports/predeterminations')).body.rows.map((row) => row.key);
  assert.ok((await outstanding()).includes(requestId));

  const expiresOn = shiftDate(await shownDate(), 180);
  const text = remittanceText('TRACE-PRE', 0, [predeterminationClaim(requestId)]);
  const ledgerBefore = await liveLedger(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pasteRemittanceByKeys(text);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Expires on');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), expiresOn);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Record predetermination PTE2026322000042: approved $732.50?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText('Recorded predetermination PTE2026322000042 for ');

  const posts = await postsTo(cursor, PRODUCING_POSTS);
  assert.equal(posts.length, 1);
  assert.match(posts[0].url, new RegExp(`/api/patients/${patient.patient_id}/predeterminations$`));
  assert.deepEqual(bodyOf<object>(posts[0]), {
    idempotency_key: `835:${PAYER_ID}:TRACE-PRE:1`,
    coverage_id: (await liveClaims(patient.patient_id)).coverages[0].coverage_id,
    plan_item_ids: [planItemId],
    number: 'PTE2026322000042',
    approved_cents: 73_250,
    expires_on: expiresOn,
    request_id: requestId,
  });
  assert.equal((await outstanding()).includes(requestId), false);
  assert.equal((await liveClaims(patient.patient_id)).claims.length, 0);
  assert.deepEqual(await liveLedger(patient.patient_id), ledgerBefore);
  const afterwards = await asUser<ChartSummaryPayload>(clinician, `/api/charts/${patient.chart_id}/summary`);
  assert.deepEqual(
    afterwards.body.predeterminations.map((row) => [row.number, row.approved_cents, row.plan_item_ids, row.expires_on, row.expired]),
    [['PTE2026322000042', 73_250, [planItemId], expiresOn, false]],
  );
  assert.deepEqual(afterwards.body.predetermination_requests, []);
});
