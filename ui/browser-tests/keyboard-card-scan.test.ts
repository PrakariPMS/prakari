import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  BookAppointmentRequest,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  ChartCommandResult,
  CoverageAddedPayload,
  InsurancePlanPayload,
  ProcedureCodeCatalogPayload,
  RecordVerificationRequest,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
  ScanInsuranceCardRequest,
} from '../src/lib/api/types.ts';
import {
  PROMPT_AFTER_SCAN,
  PROMPT_CARD_FILE,
  PROMPT_CARD_SIDE,
  PROMPT_CONFIRM_SCAN,
  PROMPT_EFFECTIVE,
  PROMPT_GROUP,
  PROMPT_MEMBER,
  PROMPT_ORDER,
  PROMPT_PLAN,
  PROMPT_SUBSCRIBER,
} from '../src/lib/menu/cardScan.ts';
import {
  PROMPT_CONFIRM,
  PROMPT_DEDUCTIBLE_REMAINING,
  PROMPT_MAX_REMAINING,
  PROMPT_OUTCOME,
  PROMPT_REFERENCE,
  PROMPT_SOURCE,
  PROMPT_VERIFIED_ON,
} from '../src/lib/menu/verification.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { openChartAsClinician, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-card-scan', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser } = ledgerKit(page);

const PNG_BYTES = Buffer.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
  0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
  0x42, 0x60, 0x82,
]);
const DAY_MS = 86_400_000;
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const CLINICAL_CHART_READ =
  /\/api\/charts\/[^/?#]+\/(?:state|header|summary|history|notes|entries|stops|plan-version|planned-items|procedure-codes|today-visit|documents(?:\/files)?|perio(?:\/[^?#]*)?)(?:[?#]|$)/;

let fileSerial = 0;

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) {
    text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  }
  return text[0].toUpperCase() + text.slice(1);
}

function shifted(date: string, days: number): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day) + days * DAY_MS).toISOString().slice(0, 10);
}

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'the runner gives each worker a demo share directory');
  return directory;
}

function placeCardFile(chartId: string, stem: string): string {
  fileSerial += 1;
  const name = `${stem}-${process.pid}-${fileSerial}.png`;
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), PNG_BYTES);
  return name;
}

function removeFiles(chartId: string, names: readonly string[]): void {
  for (const name of names) {
    rmSync(join(shareDirectory(), chartId, name), { force: true });
  }
}

async function api<T>(
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<{ status: number; body: T }> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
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

async function registerWithPriorPlan(
  today: string,
  priorPlan: InsurancePlanPayload,
  priorRef: string,
  hour: string,
): Promise<{
  patient: RegisteredPatientPayload;
  firstName: string;
  name: string;
  appointmentId: string;
  priorFrom: string;
  priorVerified: string;
}> {
  const firstName = letters(7);
  const lastName = letters(8);
  const book = await liveBook(page);
  const regBody: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: book.office_id,
    person: { first_name: firstName, last_name: lastName, birth_date: '1986-04-12', mobile_phone: null },
    responsible_person_id: null,
  };
  const created = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body: regBody });
  assert.equal(created.status, 201);
  const patient = created.body;

  const priorFrom = shifted(today, -90);
  const priorVerified = shifted(today, -60);
  const covBody: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: priorPlan.insurance_plan_id,
    subscriber_person_id: patient.person_id,
    subscriber_relationship: 'self',
    member_id: 'PRIOR-100',
    group_number: 'PRIOR-G',
    ordinal: 'primary',
    effective_from: priorFrom,
  };
  const added = await api<CoverageAddedPayload>(`/api/patients/${patient.patient_id}/coverage`, {
    method: 'POST',
    body: covBody,
  });
  assert.equal(added.status, 200);

  const verBody: RecordVerificationRequest = {
    idempotency_key: crypto.randomUUID(),
    outcome: 'benefits_confirmed',
    verified_on: priorVerified,
    terminated_on: null,
    source: 'phone',
    reference: priorRef,
    annual_max_remaining_cents: null,
    deductible_remaining_cents: null,
  };
  const verified = await api(
    `/api/patients/${patient.patient_id}/coverage/${added.body.coverage_id}/verifications`,
    { method: 'POST', body: verBody },
  );
  assert.equal(verified.status, 200);

  const clinician = await sessionFor(DEMO_USERS.clinician);
  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${encodeURIComponent(patient.chart_id)}/procedure-codes`,
  );
  const crown = catalog.body.codes.find((entry) => entry.code === 'DEMO-CRN');
  assert.ok(crown);
  const planned = await asUser<ChartCommandResult>(
    clinician,
    `/api/charts/${encodeURIComponent(patient.chart_id)}/commands`,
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
  assert.equal(planned.status, 200);

  const types = await api<BookingAppointmentTypePayload[]>(
    `/api/appointment-types?office_id=${encodeURIComponent(book.office_id)}`,
  );
  const appointmentType = types.body.find((entry) => entry.is_emergency) ?? types.body[0];
  assert.ok(appointmentType);
  const chair =
    book.operatories.find(
      (entry) =>
        entry.kind === 'chair' &&
        (appointmentType.operatory_ids.length === 0 || appointmentType.operatory_ids.includes(entry.id)),
    ) ?? book.operatories.find((entry) => entry.kind === 'chair');
  assert.ok(chair);
  const providers = await api<Array<{ id: string; role: string }>>(
    `/api/providers?office_id=${encodeURIComponent(book.office_id)}`,
  );
  const provider =
    providers.body.find(
      (entry) => appointmentType.provider_role === null || entry.role === appointmentType.provider_role,
    ) ?? providers.body[0];
  assert.ok(provider);
  const bookBody: BookAppointmentRequest = {
    idempotency_key: crypto.randomUUID(),
    patient_id: patient.patient_id,
    office_id: book.office_id,
    appointment_type_id: appointmentType.id,
    starts_local: `${today}T${hour}:00:00`,
    minutes: appointmentType.default_minutes ?? 30,
    operatory_id: chair.id,
    provider_id: provider.id,
    exam_dentist_id: null,
    double_booking_override: 'Card scan test visit',
  };
  const booked = await api<BookedAppointmentPayload>('/api/appointments', {
    method: 'POST',
    body: bookBody,
  });
  assert.equal(booked.status, 200, JSON.stringify(booked.body));

  return {
    patient,
    firstName,
    name: `${firstName} ${lastName}`,
    appointmentId: booked.body.appointment_id,
    priorFrom,
    priorVerified,
  };
}

function clinicalReads(log: readonly FetchEntry[]): string[] {
  return log
    .filter((entry) => CLINICAL_CHART_READ.test(entry.url))
    .map((entry) => `${entry.method} ${entry.status} ${entry.url}`);
}

async function cardCoverageRows(): Promise<
  Array<{ plan: string; from: string; to: string; status: string; card: string; verified: string }>
> {
  const column = (field: string) =>
    page.locator(`[data-testid="coverage-row"] [data-field="${field}"]`).allTextContents();
  const [plan, from, to, status, card, verified] = await Promise.all(
    ['plan', 'from', 'to', 'status', 'card', 'verified'].map(column),
  );
  return plan.map((_, index) => ({
    plan: plan[index],
    from: from[index],
    to: to[index],
    status: status[index],
    card: card[index].trim(),
    verified: verified[index],
  }));
}

test('W5-08: coordinator scans an unfamiliar payer card at check-in via a i effective today, verifies the new plan without overwriting prior coverage, sees Card on file on p d, and today uses the new plan', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const today = (await liveBook(page)).date;
  const catalog = (await api<InsurancePlanPayload[]>('/api/insurance-plans')).body;
  const delta = catalog.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO 50');
  const guardian = catalog.find((entry) => entry.carrier_name === 'Guardian');
  assert.ok(delta);
  assert.ok(guardian);

  const { patient, firstName, name, appointmentId, priorFrom, priorVerified } = await registerWithPriorPlan(
    today,
    delta,
    'DELTA-PRIOR-W508',
    '19',
  );
  const cardFile = placeCardFile(patient.chart_id, 'guardian-card');

  try {
    await page.reload();
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const visit = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === appointmentId);
    assert.ok(visit);

    await page.startKeyboardOnly();
    await selectVisitWithKeys(page, visit);
    await expect(page.getByTestId('panel-identity')).toContainText(delta.name);

    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'a', 'i']);
    await chooseStep(PROMPT_CARD_FILE, '1');
    await chooseStep(PROMPT_CARD_SIDE, 'f');
    await typeStep(PROMPT_PLAN, `${guardian.carrier_name} · ${guardian.name}`);
    await chooseStep(PROMPT_SUBSCRIBER, 's');
    await typeStep(PROMPT_MEMBER, 'GRD-W508');
    await typeStep(PROMPT_GROUP, 'GRP-508');
    await typeStep(PROMPT_EFFECTIVE, 'today');
    await chooseStep(PROMPT_ORDER, 'p');
    await confirmWithY(
      page,
      PROMPT_CONFIRM_SCAN,
      `Scan front card (${cardFile}) for ${name} · ${guardian.carrier_name} · ${guardian.name} · Primary from ${today}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Scanned card for ${name} · ${guardian.carrier_name} · ${guardian.name} effective ${today}.`,
    );

    await chooseStep(PROMPT_AFTER_SCAN, 'v');
    await chooseStep(PROMPT_OUTCOME, 'c');
    await typeStep(PROMPT_VERIFIED_ON, '');
    await typeStep(PROMPT_MAX_REMAINING, '');
    await typeStep(PROMPT_DEDUCTIBLE_REMAINING, '');
    await chooseStep(PROMPT_SOURCE, 'o');
    await typeStep(PROMPT_REFERENCE, 'GRD-CHECKIN-1');
    await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_CONFIRM);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${name}.`);

    await expect(page.getByTestId('panel-identity')).toContainText(guardian.name);
    await expect(page.getByTestId('panel-verify-coverage')).toHaveCount(0);
    await expect(page.getByTestId('panel-upcoming-coverage')).toHaveCount(0);

    await untilRequestsSettle(page);
    const scanPosts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && /\/coverage-cards$/.test(entry.url) && entry.done);
    assert.equal(scanPosts.length, 1);
    assert.equal(scanPosts[0].status, 201);
    const sent = JSON.parse(scanPosts[0].requestBody ?? '{}') as ScanInsuranceCardRequest;
    assert.equal(sent.side, 'front');
    assert.equal(sent.effective_from, today);
    assert.equal(sent.member_id, 'GRD-W508');

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    assert.deepEqual(await cardCoverageRows(), [
      {
        plan: `${delta.carrier_name} · ${delta.name}`,
        from: priorFrom,
        to: today,
        status: 'Ended',
        card: '—',
        verified: `Verified ${priorVerified}`,
      },
      {
        plan: `${guardian.carrier_name} · ${guardian.name}`,
        from: today,
        to: '—',
        status: 'Active',
        card: 'Card on file',
        verified: `Verified ${today}`,
      },
    ]);
    await expect(page.getByTestId('coverage-card-badge')).toHaveCount(1);
    await expect(page.getByTestId('coverage-card-badge')).toHaveText('Card on file');
    const verRefs = await page
      .locator('[data-testid="verification-row"] [data-field="reference"]')
      .allTextContents();
    assert.deepEqual(verRefs, ['GRD-CHECKIN-1', 'DELTA-PRIOR-W508']);
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const reg = (await api<RegistrationPayload>(`/api/patients/${patient.patient_id}/registration`)).body;
    assert.equal(reg.coverage.length, 2);
    assert.equal(reg.coverage[1].card_documents.length, 1);
    assert.equal(reg.coverage[1].card_documents[0].file_name, cardFile);

    assert.deepEqual(clinicalReads(await page.fetchLog()), []);

    await openChartAsClinician(page, firstName);
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    await expect(page.getByTestId('estimate-coverage')).toContainText(`${guardian.carrier_name} · ${guardian.name}`);
    await expect(page.getByTestId('estimate-coverage')).toContainText(`Verified ${today}`);
    await page.press('Escape');
  } finally {
    await api(`/api/appointments/${appointmentId}/cancel`, { method: 'POST' }).catch(() => undefined);
    removeFiles(patient.chart_id, [cardFile]);
  }
});

test('W5-08: scanning a card with a future effective date keeps the prior plan active for today while verifying the upcoming plan', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const today = (await liveBook(page)).date;
  const futureDate = shifted(today, 7);
  const catalog = (await api<InsurancePlanPayload[]>('/api/insurance-plans')).body;
  const delta = catalog.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO 50');
  const aetna = catalog.find((entry) => entry.carrier_name === 'Aetna');
  assert.ok(delta);
  assert.ok(aetna);

  const { patient, firstName, name, appointmentId, priorFrom, priorVerified } = await registerWithPriorPlan(
    today,
    delta,
    'DELTA-KEEP-TODAY',
    '20',
  );
  const cardFile = placeCardFile(patient.chart_id, 'aetna-future');

  try {
    await page.reload();
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const visit = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === appointmentId);
    assert.ok(visit);

    await page.startKeyboardOnly();
    await selectVisitWithKeys(page, visit);
    await pressSequence(page, ['Control+Space', 'a', 'i']);
    await chooseStep(PROMPT_CARD_FILE, '1');
    await chooseStep(PROMPT_CARD_SIDE, 'b');
    await typeStep(PROMPT_PLAN, `${aetna.carrier_name} · ${aetna.name}`);
    await chooseStep(PROMPT_SUBSCRIBER, 's');
    await typeStep(PROMPT_MEMBER, 'AET-FUT');
    await typeStep(PROMPT_GROUP, 'GRP-FUT');
    await typeStep(PROMPT_EFFECTIVE, '+7d');
    await chooseStep(PROMPT_ORDER, 'p');
    await confirmWithY(
      page,
      PROMPT_CONFIRM_SCAN,
      `Scan back card (${cardFile}) for ${name} · ${aetna.carrier_name} · ${aetna.name} · Primary from ${futureDate}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Scanned card for ${name} · ${aetna.carrier_name} · ${aetna.name} effective ${futureDate}.`,
    );

    await chooseStep(PROMPT_AFTER_SCAN, 'v');
    await chooseStep(PROMPT_OUTCOME, 'c');
    await typeStep(PROMPT_VERIFIED_ON, '');
    await typeStep(PROMPT_MAX_REMAINING, '');
    await typeStep(PROMPT_DEDUCTIBLE_REMAINING, '');
    await chooseStep(PROMPT_SOURCE, 'o');
    await typeStep(PROMPT_REFERENCE, 'AET-PRE-1');
    await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_CONFIRM);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${name}.`);

    await expect(page.getByTestId('panel-identity')).toContainText(delta.name);
    await expect(page.getByTestId('panel-upcoming-coverage')).toHaveText(
      `Upcoming · ${aetna.name} from ${futureDate}`,
    );

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    assert.deepEqual(await cardCoverageRows(), [
      {
        plan: `${delta.carrier_name} · ${delta.name}`,
        from: priorFrom,
        to: futureDate,
        status: 'Active',
        card: '—',
        verified: `Verified ${priorVerified}`,
      },
      {
        plan: `${aetna.carrier_name} · ${aetna.name}`,
        from: futureDate,
        to: '—',
        status: 'Upcoming',
        card: 'Card on file',
        verified: `Verified ${today}`,
      },
    ]);
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    await openChartAsClinician(page, firstName);
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    await expect(page.getByTestId('estimate-coverage')).toContainText(`${delta.carrier_name} · ${delta.name}`);
    await expect(page.getByTestId('estimate-coverage')).toContainText(`Verified ${priorVerified}`);
    await page.press('Escape');
  } finally {
    await api(`/api/appointments/${appointmentId}/cancel`, { method: 'POST' }).catch(() => undefined);
    removeFiles(patient.chart_id, [cardFile]);
  }
});

test('a i is dimmed naming patient.edit for hygienist and sends no card-scan requests', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  const visit = (await liveBook(page)).appointments[0];
  assert.ok(visit);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a']);
  const row = page.getByTestId('menu-row-appointment.scan_card');
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs patient editing access');
  await page.press('i');
  await untilRequestsSettle(page);
  const touched = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => /coverage-cards/.test(entry.url));
  assert.deepEqual(touched, []);
});
