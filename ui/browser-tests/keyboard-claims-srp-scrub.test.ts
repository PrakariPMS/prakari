import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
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
} from '../src/lib/api/types.ts';
import { monthAndDay } from '../src/lib/chart/labCase.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, runKeyboardTest, settledPostsTo, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-claims-srp-scrub', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

const SRP_CODE = 'D4341';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const MEMBER_ID = 'MB-8843410';
const SUBMIT_PROMPT = 'Submit to Delta · PPO on paper?';
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

type Json<T> = { status: number; body: T };
type Target = {
  numbering_system: string | null;
  tooth: string | null;
  surfaces: string | null;
  region_kind: string | null;
  region: string | null;
};

const WHOLE_MOUTH: Target = {
  numbering_system: null,
  tooth: null,
  surfaces: null,
  region_kind: 'whole_mouth',
  region: null,
};

function quadrant(region: string): Target {
  return {
    numbering_system: 'universal',
    tooth: null,
    surfaces: null,
    region_kind: 'quadrant',
    region,
  };
}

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

async function registerDocument(
  clinician: string,
  chartId: string,
  name: string,
  fields: { kind: string; acquired_on?: string },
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
          teeth: [],
          procedure_id: null,
          provider_id: DENTIST_ID,
          acquired_on: fields.acquired_on ?? null,
        },
      ],
    },
  });
  assert.equal(posted.status, 200, JSON.stringify(posted.body));
}

async function patientWithFourSrpProcedures(targets: Target[]): Promise<RegisteredPatientPayload> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: letters(7),
        last_name: letters(8),
        birth_date: '1984-03-09',
        mobile_phone: `555${digits(7)}`,
      },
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
    effective_from: shiftDate(today, -30),
    demote_existing_primary: false,
  };
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${registered.body.chart_id}/procedure-codes`,
  );
  const srp = catalog.body.codes.find((entry) => entry.code === SRP_CODE);
  assert.ok(srp, `no ${SRP_CODE} in the demo`);
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: targets.map((target) => ({
        command: 'complete_procedure',
        input: {
          chart_id: registered.body.chart_id,
          procedure_code_id: srp.id,
          service_date: today,
          provider_id: DENTIST_ID,
          office_id: officeId,
          target,
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      })),
    },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  return registered.body;
}

async function openCardAs(userId: string, patientId: string): Promise<void> {
  await openDayBook(page, userId);
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
}

async function liveClaims(patientId: string): Promise<PatientClaimsPayload> {
  const response = await pageJson(page, `/api/patients/${patientId}/claims`);
  assert.equal(response.status, 200);
  return response.body as PatientClaimsPayload;
}

function chartDocumentReads(log: FetchEntry[]): string[] {
  return log
    .filter(
      (entry) =>
        /\/api\/charts\/[^/]+\/documents(?:\/files)?(?:[?#]|$)/.test(entry.url) ||
        /\/api\/documents\/[^/]+\/file(?:[?#]|$)/.test(entry.url),
    )
    .map((entry) => `${entry.status} ${entry.method} ${entry.url}`);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

test('W8-03: four-quadrant D4341 blocks submit until missing quadrant is fixed with f and perio chart is attached with t, then submits', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const today = await shownDate();
  const patient = await patientWithFourSrpProcedures([
    quadrant('upper_right'),
    quadrant('upper_left'),
    quadrant('lower_left'),
    WHOLE_MOUTH,
  ]);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const perioName = placeFile(patient.chart_id, 'perio_chart');
  const xrayName = placeFile(patient.chart_id, 'radiograph');
  try {
    await registerDocument(clinician, patient.chart_id, xrayName, { kind: 'radiograph', acquired_on: today });
    await registerDocument(clinician, patient.chart_id, perioName, { kind: 'perio_chart', acquired_on: today });

    await openCardAs(DEMO_USERS.billing, patient.patient_id);
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Create a claim for ${shortDate(today)} · 4 procedures · $1140.00`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');

    const teethBefore = await page.locator('[data-testid="claim-line"] [data-field="tooth"]').allTextContents();
    assert.deepEqual(teethBefore, ['UR', 'UL', 'LL', '—']);
    await expect(page.getByTestId('claim-problem')).toHaveCount(2);
    assert.deepEqual(await page.getByTestId('claim-problem-text').allTextContents(), [
      'Line 4 D4341: D4341 needs a quadrant.',
      'D4341 needs a periodontal chart or narrative attachment for Delta.',
    ]);

    const blockedCursor = await page.fetchCursor();
    await page.press('s');
    await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
    await page.press('Enter');
    const blockedAttempts = await settledPostsTo(page, blockedCursor, /\/api\/claims\/[^/]+\/submit$/, 1);
    assert.equal(blockedAttempts[0].status, 409);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      'This claim cannot be submitted yet. D4341 needs a quadrant. D4341 needs a periodontal chart or narrative attachment for Delta.',
    );

    await openCardAs(DEMO_USERS.clinician, patient.patient_id);
    const [shownName] = await page.getByTestId('claims-name').allTextContents();
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Line 4 D4341 · Quadrant');
    await page.press('4');
    await typeStep('Line 4 D4341 · Reason for the correction', 'Add lower right quadrant');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Corrected Line 4 D4341 for ${shownName}.`);
    const teethAfter = await page.locator('[data-testid="claim-line"] [data-field="tooth"]').allTextContents();
    assert.deepEqual(teethAfter, ['UR', 'UL', 'LL', 'LR']);
    await expect(page.getByTestId('claim-problem')).toHaveCount(1);
    await expect(page.getByTestId('claim-problem-text')).toHaveText(
      'D4341 needs a periodontal chart or narrative attachment for Delta.',
    );

    await openCardAs(DEMO_USERS.billing, patient.patient_id);
    await expect(page.getByTestId('claim-problem')).toHaveCount(1);
    const stillBlockedCursor = await page.fetchCursor();
    await page.press('s');
    await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
    await page.press('Enter');
    const stillBlocked = await settledPostsTo(page, stillBlockedCursor, /\/api\/claims\/[^/]+\/submit$/, 1);
    assert.equal(stillBlocked[0].status, 409);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      'This claim cannot be submitted yet. D4341 needs a periodontal chart or narrative attachment for Delta.',
    );

    const cancelCursor = await page.fetchCursor();
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
    await page.press('1');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Attach 1 document to Delta · PPO?');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog())
        .slice(cancelCursor)
        .filter((entry) => entry.method === 'POST' && /\/attachments$/.test(entry.url)),
      [],
    );

    const attachCursor = await page.fetchCursor();
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
    await page.press('1');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Attach 1 document to Delta · PPO?');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Attachments added.');
    const attachPosts = await settledPostsTo(page, attachCursor, /\/api\/claims\/[^/]+\/attachments$/, 1);
    assert.equal(attachPosts[0].status, 200);
    await expect(page.getByTestId('claim-attachments')).toHaveText(
      `Attachments: Periodontal chart ${monthAndDay(today)}`,
    );
    await expect(page.getByTestId('claim-problem')).toHaveCount(0);

    await page.press('s');
    await expect(page.getByTestId('menu-title')).toHaveText(SUBMIT_PROMPT);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
    const claimsAfter: ClaimPayload[] = (await liveClaims(patient.patient_id)).claims;
    assert.equal(claimsAfter.length, 1);
    assert.equal(claimsAfter[0].status, 'submitted');
    assert.deepEqual(
      claimsAfter[0].lines.map((line) => line.region),
      ['upper_right', 'upper_left', 'lower_left', 'lower_right'],
    );
    assert.deepEqual(
      claimsAfter[0].attachments.map((attachment) => attachment.kind),
      ['perio_chart'],
    );
    assert.deepEqual(chartDocumentReads(await page.fetchLog()), []);
  } finally {
    removeFile(patient.chart_id, perioName);
    removeFile(patient.chart_id, xrayName);
  }
});
