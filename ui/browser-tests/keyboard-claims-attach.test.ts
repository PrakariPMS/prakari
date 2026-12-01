import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  AttachableDocumentPayload,
  ChartCommandResult,
  CoverageAddedPayload,
  InsurancePlanPayload,
  LedgerPayload,
  PatientClaimsPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { monthAndDay } from '../src/lib/chart/labCase.ts';
import { shortDate, shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-claims-attach', process.env.PRAKARI_DEMO_URL ?? '');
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
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

type Seed = { code: string; tooth: string; surfaces: string | null; daysAgo: number };
type Json<T> = { status: number; body: T };

const SAME_DAY: Seed[] = [
  { code: CROWN, tooth: '14', surfaces: null, daysAgo: 0 },
  { code: BUILDUP, tooth: '14', surfaces: 'MO', daysAgo: 0 },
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

async function patientWithClaims(seeds: Seed[]): Promise<RegisteredPatientPayload> {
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

async function registerDocument(
  clinician: string,
  chartId: string,
  name: string,
  fields: { kind: string; teeth: string[]; procedure_id?: string; acquired_on?: string },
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
          procedure_id: fields.procedure_id ?? null,
          provider_id: DENTIST_ID,
          acquired_on: fields.acquired_on ?? null,
        },
      ],
    },
  });
  assert.equal(posted.status, 200, JSON.stringify(posted.body));
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

async function openClaims(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
}

async function rowLabels(): Promise<string[]> {
  const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  return labels.map((label) => label.trim());
}

function bodyOf<T>(entry: FetchEntry): T {
  return JSON.parse(entry.requestBody) as T;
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

async function liveClaims(patientId: string): Promise<PatientClaimsPayload> {
  const response = await pageJson(page, `/api/patients/${patientId}/claims`);
  assert.equal(response.status, 200);
  return response.body as PatientClaimsPayload;
}

test('billing attaches the tooth 14 radiograph at New claim by keys and the card lists it with its tooth and date', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithClaims(SAME_DAY);
  const today = await shownDate();
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patient.patient_id}/claims`);
  const crown = view.body.unclaimed.flatMap((day) => day.procedures).find((procedure) => procedure.code === CROWN);
  assert.ok(crown);
  const radiographName = placeFile(patient.chart_id, 'radiograph');
  const photoName = placeFile(patient.chart_id, 'photo');
  try {
    await registerDocument(clinician, patient.chart_id, radiographName, {
      kind: 'radiograph',
      teeth: ['14'],
      procedure_id: crown.procedure_id,
      acquired_on: today,
    });
    await registerDocument(clinician, patient.chart_id, photoName, { kind: 'photo', teeth: ['3'] });
    const listed = await asUser<AttachableDocumentPayload[]>(
      billing,
      `/api/patients/${patient.patient_id}/claims/attachable-documents`,
    );
    assert.equal(listed.status, 200, JSON.stringify(listed.body));
    assert.deepEqual(
      listed.body.map((row) => ({
        kind: row.kind,
        teeth: row.teeth,
        procedure_code: row.procedure_code,
        acquired_on: row.acquired_on,
      })),
      [
        { kind: 'photo', teeth: ['3'], procedure_code: null, acquired_on: null },
        { kind: 'radiograph', teeth: ['14'], procedure_code: CROWN, acquired_on: today },
      ],
    );
    const radiographId = listed.body[1].document_id;
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
    assert.deepEqual(await rowLabels(), [
      'No attachment',
      `Photo · #3 · no date`,
      `Radiograph · #14 · ${CROWN} · ${monthAndDay(today)}`,
    ]);
    await expect(page.locator('#menu-rows .row.hi .label')).toHaveText('No attachment');
    const cursor = await page.fetchCursor();
    await page.press('2');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Create a claim for ${shortDate(today)} · 2 procedures · $1800.00 · 1 attachment`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
    await expect(page.getByTestId('claim-attachments')).toHaveText(`Attachments: Radiograph #14 ${monthAndDay(today)}`);
    await untilRequestsSettle(page);
    const posts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/api\/patients\/[^/]+\/claims$/.test(entry.url) && entry.done);
    assert.equal(posts.length, 1);
    assert.deepEqual(bodyOf<{ document_ids: string[] }>(posts[0]).document_ids, [radiographId]);
    const stored = (await liveClaims(patient.patient_id)).claims;
    assert.equal(stored.length, 1);
    assert.deepEqual(stored[0].attachments, [
      { document_id: radiographId, kind: 'radiograph', teeth: ['14'], acquired_on: today, sent: false, sent_at: null },
    ]);
    assert.deepEqual(chartDocumentReads(await page.fetchLog()), []);
  } finally {
    removeFile(patient.chart_id, radiographName);
    removeFile(patient.chart_id, photoName);
  }
});

test('a patient with no registered document sees no Attachments step and the claim is created with an empty document_ids', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithClaims(SAME_DAY);
  const today = await shownDate();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openClaims();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Create a claim for ${shortDate(today)} · 2 procedures · $1800.00`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await expect(page.getByTestId('claim-attachments')).toHaveCount(0);
  await untilRequestsSettle(page);
  const posts = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && /\/api\/patients\/[^/]+\/claims$/.test(entry.url) && entry.done);
  assert.equal(posts.length, 1);
  assert.deepEqual(bodyOf<{ document_ids: string[] }>(posts[0]).document_ids, []);
  const stored = (await liveClaims(patient.patient_id)).claims;
  assert.equal(stored.length, 1);
  assert.deepEqual(stored[0].attachments, []);
});

test('Enter on Attachments with nothing marked creates the claim with an empty document_ids', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithClaims(SAME_DAY);
  const today = await shownDate();
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patient.patient_id}/claims`);
  const crown = view.body.unclaimed.flatMap((day) => day.procedures).find((procedure) => procedure.code === CROWN);
  assert.ok(crown);
  const radiographName = placeFile(patient.chart_id, 'radiograph');
  const photoName = placeFile(patient.chart_id, 'photo');
  try {
    await registerDocument(clinician, patient.chart_id, radiographName, {
      kind: 'radiograph',
      teeth: ['14'],
      procedure_id: crown.procedure_id,
      acquired_on: today,
    });
    await registerDocument(clinician, patient.chart_id, photoName, { kind: 'photo', teeth: ['3'] });
    const listed = await asUser<AttachableDocumentPayload[]>(
      billing,
      `/api/patients/${patient.patient_id}/claims/attachable-documents`,
    );
    assert.equal(listed.status, 200, JSON.stringify(listed.body));
    assert.deepEqual(
      listed.body.map((row) => row.kind),
      ['photo', 'radiograph'],
    );
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
    assert.deepEqual(await rowLabels(), [
      'No attachment',
      `Photo · #3 · no date`,
      `Radiograph · #14 · ${CROWN} · ${monthAndDay(today)}`,
    ]);
    await expect(page.locator('#menu-rows .row.hi .label')).toHaveText('No attachment');
    await expect(page.locator('#menu-rows [aria-pressed="true"]')).toHaveCount(0);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(`Create a claim for ${shortDate(today)} · 2 procedures · $1800.00`);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
    await expect(page.getByTestId('claim-attachments')).toHaveCount(0);
    await untilRequestsSettle(page);
    const posts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/api\/patients\/[^/]+\/claims$/.test(entry.url) && entry.done);
    assert.equal(posts.length, 1);
    assert.deepEqual(bodyOf<{ document_ids: string[] }>(posts[0]).document_ids, []);
    const stored = (await liveClaims(patient.patient_id)).claims;
    assert.equal(stored.length, 1);
    assert.deepEqual(stored[0].attachments, []);
    assert.deepEqual(chartDocumentReads(await page.fetchLog()), []);
  } finally {
    removeFile(patient.chart_id, radiographName);
    removeFile(patient.chart_id, photoName);
  }
});
