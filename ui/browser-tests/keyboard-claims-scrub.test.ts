import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ClaimPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  PatientClaimsPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  SubmitClaimRequest,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, delay, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, runKeyboardTest, settledPostsTo as settledPostsOf, typeIntoFocused } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-claims-scrub', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

const CROWN = 'DEMO-CRN';
const NEXT_EDITION = 'DEMO-NEXT';
const AGED = 'DEMO-BLD';
const SUGGESTED = 'DEMO-OLD';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const MEMBER_ID = 'MB-7710442';
const PERMISSION_NEEDED = 'Needs own chart correction access';
const REASON_PROMPT = 'Reason to submit despite the warning';
const SUBMIT_PROMPT = 'Submit to Delta · PPO on paper?';

type Json<T> = { status: number; body: T };
type Problem = ClaimPayload['problems'][number];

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

async function api<T>(path: string): Promise<Json<T>> {
  const response = await pageJson(page, path);
  return { status: response.status, body: response.body as T };
}

async function shownDate(): Promise<string> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return shown;
}

type Target = { numbering_system: string | null; tooth: string | null; surfaces: string | null; region_kind: string | null; region: string | null };

const WHOLE_MOUTH: Target = { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null };
const QUADRANT: Target = { numbering_system: 'universal', tooth: null, surfaces: null, region_kind: 'quadrant', region: 'upper_right' };
const TOOTH_THIRTY: Target = { numbering_system: 'universal', tooth: '30', surfaces: null, region_kind: null, region: null };

async function patientWithCrownOnNoTooth(): Promise<RegisteredPatientPayload> {
  return patientWithProcedure(CROWN, WHOLE_MOUTH, 0);
}

async function patientWithProcedure(code: string, target: Target, daysAgo: number): Promise<RegisteredPatientPayload> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: { first_name: letters(7), last_name: letters(8), birth_date: '1984-03-09', mobile_phone: `555${digits(7)}` },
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
    group_number: null,
    ordinal: 'primary',
    effective_from: shiftDate(today, -Math.max(daysAgo, 0) - 30),
  };
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const crown = catalog.body.codes.find((entry) => entry.code === code);
  assert.ok(crown, `no ${code} in the demo`);
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_completed_procedure',
          input: {
            chart_id: registered.body.chart_id,
            procedure_code_id: crown.id,
            service_date: shiftDate(today, -daysAgo),
            provider_id: DENTIST_ID,
            office_id: officeId,
            target,
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  return registered.body;
}

async function agedPatientId(): Promise<string> {
  const people = await api<Array<{ patient_id: string; chart_number: string | null }>>('/api/people?q=C-1025');
  const aged = people.body.find((person) => person.chart_number === 'C-1025');
  assert.ok(aged, 'no C-1025 in the demo');
  return aged.patient_id;
}

async function liveClaims(patientId: string): Promise<PatientClaimsPayload> {
  const response = await api<PatientClaimsPayload>(`/api/patients/${patientId}/claims`);
  assert.equal(response.status, 200);
  return response.body;
}

function claimWithCode(view: PatientClaimsPayload, code: string): ClaimPayload | undefined {
  return view.claims.find((claim) => claim.lines.some((line) => line.code === code));
}

async function ensureClaimWithCode(patientId: string, code: string): Promise<ClaimPayload> {
  const billing = await sessionFor(DEMO_USERS.billing);
  const before = await liveClaims(patientId);
  const existing = claimWithCode(before, code);
  if (existing !== undefined) return existing;
  const day = before.unclaimed.find((entry) => entry.procedures.some((procedure) => procedure.code === code));
  assert.ok(day, `no unclaimed ${code} for the patient`);
  const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${patientId}/claims`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: before.coverages[0].coverage_id,
      procedure_ids: day.procedures.map((procedure) => procedure.procedure_id),
    },
  });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  const claim = claimWithCode(await liveClaims(patientId), code);
  assert.ok(claim);
  return claim;
}

async function openCardAs(userId: string, patientId: string): Promise<void> {
  await openDayBook(page, userId);
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
}

async function highlightClaimWithCode(code: string): Promise<void> {
  const total = await page.getByTestId('claim-row').count();
  for (let index = 0; index < total; index += 1) {
    const codes = await page.locator('[data-testid="claim-line"] [data-field="code"]').allTextContents();
    if (codes.includes(code)) return;
    await page.press('j');
  }
  throw new Error(`no claim row shows ${code}`);
}

async function postsTo(cursor: number, pattern: RegExp): Promise<FetchEntry[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && pattern.test(entry.url) && entry.done);
}

function bodyOf<T>(entry: FetchEntry): T {
  return JSON.parse(entry.requestBody) as T;
}

async function requested(cursor: number, path: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path))) return;
    await delay(50);
  }
  throw new Error(`${path} was never requested`);
}

async function typeStep(title: string, text: string | null): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function problemTexts(): Promise<string[]> {
  return page.getByTestId('claim-problem-text').allTextContents();
}

function problemOf(claim: ClaimPayload, code: string): Problem {
  const found = claim.problems.find((problem) => problem.code === code);
  assert.ok(found, `no ${code} problem on the claim`);
  return found;
}

function lineLabel(claim: ClaimPayload, problem: Problem): string {
  const line = claim.lines.find((entry) => entry.line_number === problem.line_number);
  return `Line ${problem.line_number} ${line?.code}`;
}

async function claimById(patientId: string, claimId: string): Promise<ClaimPayload> {
  const claim = (await liveClaims(patientId)).claims.find((entry) => entry.claim_id === claimId);
  assert.ok(claim);
  return claim;
}

test('a crown on no tooth shows the tooth problem and f dimmed to the biller, the dentist fixes the tooth from the same card and the biller then submits', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithCrownOnNoTooth();
  const claimId = (await ensureClaimWithCode(patient.patient_id, CROWN)).claim_id;
  const problem = problemOf(await claimById(patient.patient_id, claimId), 'tooth_missing');
  assert.equal(problem.severity, 'error');
  assert.equal(problem.field, 'tooth');

  await openCardAs(DEMO_USERS.billing, patient.patient_id);
  await expect(page.getByTestId('claim-problem')).toHaveCount(1);
  await expect(page.getByTestId('claim-problem')).toHaveAttribute('data-severity', 'error');
  await expect(page.getByTestId('claim-problem-label')).toHaveText('Error');
  await expect(page.getByTestId('claim-problem-text')).toHaveText(`Line 1 ${CROWN}: ${problem.message}`);
  const cursor = await page.fetchCursor();
  await page.press('f');
  const row = page.getByTestId('menu-row-claims.fix');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText(PERMISSION_NEEDED);
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Claims');
  assert.deepEqual(await postsTo(cursor, /\/commands$/), []);

  await openCardAs(DEMO_USERS.clinician, patient.patient_id);
  await expect(page.getByTestId('claim-problem-text')).toHaveText(`Line 1 ${CROWN}: ${problem.message}`);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const fixCursor = await page.fetchCursor();
  await page.press('f');
  await typeStep(`Line 1 ${CROWN} · Tooth`, '8');
  await typeStep(`Line 1 ${CROWN} · Reason for the correction`, 'Charted on no tooth');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Corrected Line 1 ${CROWN} for ${shownName}.`);
  await expect(page.getByTestId('claim-problem')).toHaveCount(0);
  const posts = await postsTo(fixCursor, /\/api\/charts\/[^/]+\/commands$/);
  assert.equal(posts.length, 1);
  const command = bodyOf<{ commands: Array<Record<string, unknown>> }>(posts[0]).commands[0];
  assert.equal(command.command, 'revise_procedure');
  assert.equal(command.procedure_id, problem.procedure_id);
  assert.equal(command.reason, 'Charted on no tooth');
  assert.equal('code' in command, false);
  assert.deepEqual(command.target, { numbering_system: 'universal', tooth: '8', surfaces: null, region_kind: null, region: null });
  const fixed = await claimById(patient.patient_id, claimId);
  assert.deepEqual(fixed.problems, []);
  assert.equal(fixed.lines[0].tooth, '8');
  assert.equal(fixed.status, 'created');

  await openCardAs(DEMO_USERS.billing, patient.patient_id);
  await expect(page.getByTestId('claim-problem')).toHaveCount(0);
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
  assert.equal((await claimById(patient.patient_id, claimId)).status, 'submitted');
});

test('a code not valid on the date of service shows the problem with the valid code suggested and the dentist picks the suggestion with f', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patientId = await agedPatientId();
  const before = await ensureClaimWithCode(patientId, NEXT_EDITION);
  const problem = problemOf(before, 'code_not_effective');
  assert.equal(problem.severity, 'error');
  assert.equal(problem.field, 'code');
  assert.deepEqual(problem.suggested_codes, [SUGGESTED]);

  await openCardAs(DEMO_USERS.billing, patientId);
  await highlightClaimWithCode(NEXT_EDITION);
  const shown = (await problemTexts()).filter((text) => text.includes(problem.message));
  assert.deepEqual(shown, [`${lineLabel(before, problem)}: ${problem.message}`]);
  await expect(page.getByTestId('claim-problem-suggestion')).toHaveText(`Suggested: ${SUGGESTED}`);

  await openCardAs(DEMO_USERS.clinician, patientId);
  await highlightClaimWithCode(NEXT_EDITION);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  const fixable = before.problems.filter((entry) => entry.procedure_id !== null && entry.field !== null);
  const cursor = await page.fetchCursor();
  await page.press('f');
  if (fixable.length > 1) {
    await expect(page.getByTestId('menu-title')).toHaveText('Problem to fix');
    await page.press(String(fixable.indexOf(problem) + 1));
  }
  const where = lineLabel(before, problem);
  await expect(page.getByTestId('menu-title')).toHaveText(`${where} · Code`);
  await expect(page.getByTestId('menu-row-code:DEMO-OLD')).toContainText(SUGGESTED);
  await page.press('1');
  await typeStep(`${where} · Reason for the correction`, 'Valid code for the date');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Corrected ${where} for ${shownName}.`);
  const posts = await postsTo(cursor, /\/api\/charts\/[^/]+\/commands$/);
  assert.equal(posts.length, 1);
  const command = bodyOf<{ commands: Array<Record<string, unknown>> }>(posts[0]).commands[0];
  assert.equal(command.code, SUGGESTED);
  assert.equal(command.procedure_id, problem.procedure_id);
  const after = (await liveClaims(patientId)).claims.find((claim) => claim.claim_id === before.claim_id);
  assert.ok(after);
  assert.equal(after.problems.some((entry) => entry.code === 'code_not_effective'), false);
  assert.equal(after.lines.some((line) => line.code === SUGGESTED), true);
  assert.equal(after.lines.some((line) => line.code === NEXT_EDITION), false);
  assert.equal((await problemTexts()).some((text) => text.includes(problem.message)), false);
});

test('a filing-limit warning asks for a reason on s, submits with it and the card shows the claim submitted', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patientId = await agedPatientId();
  const before = await ensureClaimWithCode(patientId, AGED);
  const warning = problemOf(before, 'filing_limit_passed');
  assert.equal(warning.severity, 'warning');

  await openCardAs(DEMO_USERS.billing, patientId);
  await highlightClaimWithCode(AGED);
  const row = page.locator('[data-testid="claim-problem"][data-severity="warning"]');
  await expect(row).toHaveCount(1);
  await expect(row.locator('[data-testid="claim-problem-label"]')).toHaveText('Warning');
  await expect(row.locator('[data-testid="claim-problem-text"]')).toHaveText(warning.message);
  const cursor = await page.fetchCursor();
  await page.press('s');
  await typeStep(REASON_PROMPT, 'Payer confirmed late filing by phone');
  await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
  const posts = await postsTo(cursor, /\/api\/claims\/[^/]+\/submit$/);
  assert.equal(posts.length, 1);
  assert.equal(posts[0].status, 200);
  assert.equal(bodyOf<SubmitClaimRequest>(posts[0]).override_reason, 'Payer confirmed late filing by phone');
  const stored = (await liveClaims(patientId)).claims.find((claim) => claim.claim_id === before.claim_id);
  assert.equal(stored?.status, 'submitted');
  assert.deepEqual(stored?.problems, []);
});

test('a claim with only errors does not ask for a reason and the server sentence shows while the claim stays Created', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patientId = await agedPatientId();
  const claim = await ensureClaimWithCode(patientId, CROWN);
  assert.equal(claim.problems.some((entry) => entry.severity === 'warning'), false);
  assert.equal(claim.problems.some((entry) => entry.severity === 'error'), true);

  await openCardAs(DEMO_USERS.billing, patientId);
  await highlightClaimWithCode(CROWN);
  const cursor = await page.fetchCursor();
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
  await page.press('Enter');
  const attempts = await settledPostsOf(page, cursor, /\/api\/claims\/[^/]+\/submit$/, 1);
  assert.equal(attempts.length, 1);
  assert.equal(attempts[0].status, 409);
  assert.equal('override_reason' in bodyOf<SubmitClaimRequest>(attempts[0]), false);
  const billing = await sessionFor(DEMO_USERS.billing);
  const replayed = await asUser<{ error: string; message: string }>(billing, attempts[0].url.replace(/^https?:\/\/[^/]+/, ''), {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(replayed.body.error, 'claim_scrub_failed');
  assert.match(replayed.body.message, /^This claim cannot be submitted yet\. /);
  await expect(page.getByTestId('registration-toast')).toHaveText(replayed.body.message);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  const stored = (await liveClaims(patientId)).claims.find((entry) => entry.claim_id === claim.claim_id);
  assert.equal(stored?.status, 'created');
  await expect(page.getByTestId('claim-summary')).toContainText('Created');
});

test('f on a created claim whose only problem is the filing-limit warning offers the draft line fields instead of the warning', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithProcedure(AGED, TOOTH_THIRTY, 197);
  const claim = await ensureClaimWithCode(patient.patient_id, AGED);
  assert.equal(claim.status, 'created');
  assert.deepEqual(
    claim.problems.map((entry) => [entry.code, entry.severity]),
    [['filing_limit_passed', 'warning']],
  );
  await openCardAs(DEMO_USERS.clinician, patient.patient_id);
  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText(`Line 1 ${AGED} · Field`);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/commands$/), []);
});

async function daysUntilNextEdition(): Promise<number> {
  const today = await shownDate();
  const [year] = today.split('-').map(Number);
  return Math.round((Date.UTC(year + 1, 0, 1) - Date.parse(`${today}T00:00:00Z`)) / 86_400_000);
}

for (const [name, target] of [
  ['whole-mouth', WHOLE_MOUTH],
  ['quadrant', QUADRANT],
] as const) {
  test(`f changes the code of a draft claim line charted on a ${name} target to the replacement code and the retired problem clears`, async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const patient = await patientWithProcedure(SUGGESTED, target, -(await daysUntilNextEdition()));
    const before = await ensureClaimWithCode(patient.patient_id, SUGGESTED);
    assert.equal(before.problems.some((entry) => entry.code === 'code_retired'), true);
    await openCardAs(DEMO_USERS.clinician, patient.patient_id);
    const cursor = await page.fetchCursor();
    await page.press('f');
    const where = `Line 1 ${SUGGESTED}`;
    await expect(page.getByTestId('menu-title')).toHaveText(`${where} · Code`);
    await page.press('1');
    await typeStep(`${where} · Reason for the correction`, 'Valid code for the date');
    await expect(page.getByTestId('registration-toast')).toContainText('Corrected');
    const posts = await postsTo(cursor, /\/api\/charts\/[^/]+\/commands$/);
    assert.equal(posts.length, 1);
    assert.equal(posts[0].status, 200);
    const command = bodyOf<{ commands: Array<Record<string, unknown>> }>(posts[0]).commands[0];
    assert.equal(command.code, NEXT_EDITION);
    assert.deepEqual(command.target, target);
    const after = await claimById(patient.patient_id, before.claim_id);
    assert.equal(after.lines[0].code, NEXT_EDITION);
    assert.equal(after.problems.some((entry) => entry.code === 'code_retired'), false);
    await expect(page.getByTestId('claim-problem')).toHaveCount(after.problems.length);
  });
}

test('a fix that lands after Esc closed the card says which line was corrected for whom and the card stays closed', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithCrownOnNoTooth();
  await ensureClaimWithCode(patient.patient_id, CROWN);
  await openCardAs(DEMO_USERS.clinician, patient.patient_id);
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  await page.press('f');
  await typeStep(`Line 1 ${CROWN} · Tooth`, '9');
  await expect(page.getByTestId('menu-title')).toHaveText(`Line 1 ${CROWN} · Reason for the correction`);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Late');
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/claims`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, `/api/patients/${patient.patient_id}/claims`);
    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Corrected Line 1 ${CROWN} for ${shownName}.`);
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/charts\/[^/]+\/commands$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});
