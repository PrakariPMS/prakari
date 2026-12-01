import assert from 'node:assert/strict';
import { after, beforeEach, describe } from 'node:test';
import type { AddCoverageRequest, ClaimLinePayload, ClaimPayload, CoverageAddedPayload, DaySheetPayload, EobPostedPayload, InsurancePlanPayload, LedgerPayload, PatientClaimsPayload, PostEobRequest, RegisteredPatientPayload, ReportPayload } from '../src/lib/api/types.ts';
import { NOT_ALLOWED_FOR_CLAIM, NOTHING_TO_RECOUP } from '../src/lib/menu/claims.ts';
import { formatCents, NO_VALUE } from '../src/lib/menu/ledger.ts';
import { localDateOf } from '../src/lib/menu/notes.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-claims-follow', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-claims-follow', () => {
  const test = bindKeyboardTests(page);

  const CROWN = 'DEMO-CRN';

  const BUILDUP = 'DEMO-BLD';

  const ADULT_BIRTH = '1984-03-09';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const SECOND_PAYER_NOTE = "A second payer's share is not figured; no coordination method is on file.";

  const DELTA_MEMBER = 'MB-5521907';

  const AETNA_MEMBER = 'AETNA-7712';

  const DELTA_GROUP = 'GRP-4471';

  const AETNA_GROUP = 'GRP-8804';

  type Seed = { code: string; tooth: string; surfaces: string | null; daysAgo: number };

  type Json<T> = { status: number; body: T };

  const SAME_DAY: Seed[] = [
    { code: CROWN, tooth: '14', surfaces: null, daysAgo: 0 },
    { code: BUILDUP, tooth: '14', surfaces: 'MO', daysAgo: 0 },
  ];

  const PAID_BY_ENTER: Record<string, number> = { [CROWN]: 29_500, [BUILDUP]: 7_125 };

  const PAID_ABOVE_THE_BILLED: Record<string, number> = { [CROWN]: 70_000, [BUILDUP]: 7_125 };

  const SCENARIO_PAID_CENTS = 73_250;

  const SCENARIO_ALLOWED_CENTS = 146_500;

  const PROCEDURE_FEE_CENTS = 180_000;

  const PRIMARY_PAID_BY_CODE: Record<string, number> = { [CROWN]: 50_000, [BUILDUP]: 23_250 };

  type PrimaryLine = {
    code: string;
    paid: number;
    patient: number;
    writeOff: number;
    fee: number;
    allowed: number;
  };

  function primaryRemittance(lines: readonly ClaimLinePayload[]): PrimaryLine[] {
    return lines.map((line) => {
      const paid = PRIMARY_PAID_BY_CODE[line.code];
      if (paid === undefined) throw new Error(`no paid amount keyed for ${line.code}`);
      assert.equal(line.expected_cents, null);
      const writeOff = line.fee_cents - line.allowed_cents;
      const patient = line.allowed_cents - paid;
      const distinct = [paid, patient, line.allowed_cents, line.fee_cents, writeOff, line.fee_cents - paid];
      for (const amount of distinct) assert.equal(distinct.filter((value) => value === amount).length, 1);
      assert.ok(paid > 0 && patient > 0 && writeOff > 0);
      return { code: line.code, paid, patient, writeOff, fee: line.fee_cents, allowed: line.allowed_cents };
    });
  }

  function cents(rows: readonly PrimaryLine[], pick: (row: PrimaryLine) => number): number {
    return rows.reduce((total, row) => total + pick(row), 0);
  }

  function heldEob(row: PrimaryLine): string {
    return `Allowed ${formatCents(row.allowed)} · Write-off ${formatCents(row.writeOff)} held · Paid ${formatCents(row.paid)} · Patient ${formatCents(row.patient)}`;
  }

  function followCells(row: PrimaryLine): string[] {
    return [
      formatCents(row.fee - row.paid),
      formatCents(row.patient),
      formatCents(row.writeOff),
      formatCents(row.fee),
      formatCents(row.paid),
      formatCents(row.allowed),
    ];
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

  function typedDollars(cents: number): string {
    return `${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
  }

  function shownCents(text: string): number {
    assert.equal(text.charAt(0), '$');
    const [dollars, cents] = text.slice(1).split('.');
    assert.equal(cents.length, 2);
    return Number(dollars) * 100 + Number(cents);
  }

  function byCode(left: readonly [string, number | string], right: readonly [string, number | string]): number {
    return left[0] < right[0] ? -1 : left[0] > right[0] ? 1 : 0;
  }

  function lineTitle(line: ClaimLinePayload): string {
    return [line.code, line.tooth, line.surfaces].filter((part) => part !== null && part !== '').join(' ');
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
    const delta = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(delta, 'no Delta PPO plan in the demo');
    const primary: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: delta.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: DELTA_MEMBER,
      group_number: DELTA_GROUP,
      ordinal: 'primary',
      effective_from: shiftDate(today, -30),
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: primary,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(
      clinician,
      `/api/charts/${registered.body.chart_id}/procedure-codes`,
    );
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
    const recorded = await asUser<unknown>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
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

  async function addAetnaSecondary(patient: RegisteredPatientPayload): Promise<void> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const aetna = plans.body.find((entry) => entry.carrier_name === 'Aetna' && entry.name === 'PPO');
    assert.ok(aetna, 'no Aetna PPO plan in the demo');
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${patient.patient_id}/coverage`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        insurance_plan_id: aetna.insurance_plan_id,
        subscriber_person_id: patient.person_id,
        subscriber_relationship: 'self',
        member_id: AETNA_MEMBER,
        group_number: AETNA_GROUP,
        ordinal: 'secondary',
        effective_from: shiftDate(await shownDate(), -30),
      },
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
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

  async function openLedger(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-header')).toBeVisible();
  }

  async function typeStep(title: string, text: string | null): Promise<void> {
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
    await page.press('Enter');
  }

  async function fieldsOf(fields: string[]): Promise<string[][]> {
    const columns = await Promise.all(
      fields.map((field) => page.locator(`[data-testid="claim-line"] [data-field="${field}"]`).allTextContents()),
    );
    return columns[0].map((_, index) => columns.map((column) => column[index]));
  }

  async function heldFollow(): Promise<{ patientId: string; primary: ClaimPayload; follow: ClaimPayload }> {
    await openDayBook(page, DEMO_USERS.billing);
    const patient = await patientWithClaims(SAME_DAY);
    await addAetnaSecondary(patient);
    const billing = await sessionFor(DEMO_USERS.billing);
    const before = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patient.patient_id}/claims`);
    const primaryCoverage = before.body.coverages.find((coverage) => coverage.ordinal === 'primary');
    const secondaryCoverage = before.body.coverages.find((coverage) => coverage.ordinal === 'secondary');
    assert.ok(primaryCoverage && secondaryCoverage);
    assert.equal(primaryCoverage.carrier, 'Delta');
    assert.equal(secondaryCoverage.carrier, 'Aetna');
    assert.notEqual(primaryCoverage.member_id, secondaryCoverage.member_id);
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${patient.patient_id}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: primaryCoverage.coverage_id,
        procedure_ids: before.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const primaryCard = (await liveClaims(patient.patient_id)).claims[0];
    assert.equal(primaryCard.claim_id, created.body.claim_id);
    const line = (code: string) => primaryCard.lines.find((entry) => entry.code === code);
    const crown = line(CROWN);
    const buildup = line(BUILDUP);
    assert.ok(crown && buildup);
    const posted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/eob`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        office_id: (await liveBook(page)).office_id,
        method: 'check',
        lines: [
          {
            procedure_id: crown.procedure_id,
            allowed_cents: crown.allowed_cents,
            write_off_cents: 27_000,
            paid_cents: 59_000,
            patient_cents: 59_000,
            reason_codes: ['CO-45'],
          },
          {
            procedure_id: buildup.procedure_id,
            allowed_cents: buildup.allowed_cents,
            write_off_cents: 6_500,
            paid_cents: 14_250,
            patient_cents: 14_250,
            reason_codes: ['CO-45'],
          },
        ],
      },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    const cards = (await liveClaims(patient.patient_id)).claims;
    const follow = cards.find((claim) => claim.follows_claim_id === created.body.claim_id);
    assert.ok(follow);
    const followSubmitted = await asUser<unknown>(billing, `/api/claims/${follow.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(followSubmitted.status, 200, JSON.stringify(followSubmitted.body));
    const shown = (await liveClaims(patient.patient_id)).claims;
    const primary = shown.find((claim) => claim.claim_id === created.body.claim_id);
    const submittedFollow = shown.find((claim) => claim.claim_id === follow.claim_id);
    assert.ok(primary && submittedFollow);
    return { patientId: patient.patient_id, primary, follow: submittedFollow };
  }

  async function keyFollowEob(follow: ClaimPayload, paidByCode: Record<string, number>): Promise<void> {
    await page.press('e');
    for (const line of follow.lines) {
      const paid = paidByCode[line.code];
      assert.equal(typeof paid, 'number');
      const title = lineTitle(line);
      await typeStep(`${title} · Allowed`, null);
      await typeStep(`${title} · Paid`, typedDollars(paid));
      await typeStep(`${title} · Patient`, null);
      await typeStep(`${title} · Write-off`, null);
    }
    await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
    await page.press('k');
  }

  test('Enter after Paid on a follow claim posts the held write-off and leaves the patient owing 366.25', async () => {
    const { patientId, primary, follow } = await heldFollow();
    assert.equal(primary.carrier, 'Delta');
    assert.equal(follow.carrier, 'Aetna');
    await makeCurrent(patientId);
    await page.startKeyboardOnly();
    const zone = (await liveBook(page)).timezone;
    const held = await liveLedger(patientId);
    const submitted = held.pending_claims.map((claim) => claim.submitted_at).filter((stamp): stamp is string => stamp !== null);
    assert.equal(submitted.length, 1);
    await openLedger();
    await expect(page.locator('[data-testid="ledger-row"][data-kind="Write-off"]')).toHaveCount(0);
    assert.deepEqual(
      held.rows.filter((row) => row.kind === 'write_off'),
      [],
    );
    assert.equal(held.credit_cents, 0);
    assert.equal(primary.held_write_off_cents, 33_500);
    assert.equal(follow.held_write_off_cents, 33_500);
    assert.equal(held.patient_due_cents, 0);
    assert.equal(held.insurance_pending_cents, 73_250);
    assert.equal(held.write_off_pending_cents, 33_500);
    assert.equal(held.balance_cents, 106_750);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes $0.00 · Awaiting insurance $732.50 (claim submitted ${shortDate(localDateOf(zone, submitted[0]))}) · Write-off pending $335.00 · Credit $0.00`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('ledger-header')).toHaveCount(0);
    await openClaims();
    await expect(page.getByTestId('claim-row')).toHaveCount(2);
    const summaries = await page.locator('[data-testid="claim-row"] > span').allTextContents();
    assert.deepEqual(summaries, [
      'Primary · Delta · PPO · Closed · Fee $1800.00 · Allowed $1465.00',
      'Secondary · Aetna · PPO · Submitted · Fee $1067.50 · Allowed $1800.00',
    ]);
    assert.equal(await page.getByTestId('claim-row').first().attribute('data-claim-id'), primary.claim_id);
    assert.equal(await page.getByTestId('claim-row').nth(1).attribute('data-claim-id'), follow.claim_id);
    await expect(page.getByTestId('claim-link')).toHaveCount(0);
    await expect(page.locator('[data-testid="claim-line"] [data-field="billed"]')).toHaveCount(0);
    const primaryLines = await fieldsOf(['code', 'eob']);
    const primaryByCode = new Map(primaryLines.map((row) => [row[0], row[1]]));
    assert.equal(primaryByCode.get(CROWN), 'Allowed $1180.00 · Write-off $270.00 held · Paid $590.00 · Patient $590.00');
    assert.equal(primaryByCode.get(BUILDUP), 'Allowed $285.00 · Write-off $65.00 held · Paid $142.50 · Patient $142.50');
    await page.press('j');
    await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
    const serviceDates = primary.lines.map((line) => line.service_date).filter((date) => date !== '').sort();
    await expect(page.getByTestId('claim-link')).toHaveText(`Secondary to the Delta claim of ${shortDate(serviceDates[0])}`);
    const followLines = await fieldsOf(['code', 'fee', 'billed', 'held', 'allowed', 'eob']);
    const followByCode = new Map(followLines.map((row) => [row[0], row.slice(1)]));
    assert.deepEqual(followByCode.get(CROWN), ['$860.00', '$590.00', '$270.00', '$1450.00', NO_VALUE]);
    assert.deepEqual(followByCode.get(BUILDUP), ['$207.50', '$142.50', '$65.00', '$350.00', NO_VALUE]);
    assert.deepEqual(await fieldsOf(['expected']), [['unknown'], ['unknown']]);
    const marks = page.locator('[data-testid="claim-line"] [data-field="expected"] [data-testid="basis-mark"]');
    await expect(marks).toHaveCount(2);
    assert.deepEqual(await marks.allTextContents(), ['unknown', 'unknown']);
    for (const index of [0, 1]) {
      assert.equal(await marks.nth(index).attribute('title'), `Unknown: ${SECOND_PAYER_NOTE}`);
      assert.equal(await marks.nth(index).attribute('aria-label'), `Unknown: ${SECOND_PAYER_NOTE}`);
    }
    const [shownName] = await page.getByTestId('claims-name').allTextContents();
    const cursor = await page.fetchCursor();
    await keyFollowEob(follow, PAID_BY_ENTER);
    await expect(page.getByTestId('menu-title')).toHaveText(
      'Post EOB · Write-off $335.00 · Insurance $366.25 · Patient $366.25 · Check',
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Posted EOB for ${shownName}: write-off $335.00, insurance $366.25, patient $366.25.`,
    );
    const requests = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && /\/api\/claims\/[^/]+\/eob$/.test(entry.url) && entry.done);
    assert.equal(requests.length, 1);
    const sent = JSON.parse(requests[0].requestBody) as PostEobRequest;
    assert.equal(sent.method, 'check');
    const sentByProcedure = new Map(sent.lines.map((line) => [line.procedure_id, line]));
    const crown = follow.lines.find((line) => line.code === CROWN);
    const buildup = follow.lines.find((line) => line.code === BUILDUP);
    assert.ok(crown && buildup);
    const crownSent = sentByProcedure.get(crown.procedure_id);
    const buildupSent = sentByProcedure.get(buildup.procedure_id);
    assert.ok(crownSent && buildupSent);
    assert.deepEqual(
      [crownSent.allowed_cents, crownSent.write_off_cents, crownSent.paid_cents, crownSent.patient_cents, crownSent.open_cents],
      [145_000, 27_000, 29_500, 29_500, 0],
    );
    assert.deepEqual(
      [buildupSent.allowed_cents, buildupSent.write_off_cents, buildupSent.paid_cents, buildupSent.patient_cents, buildupSent.open_cents],
      [35_000, 6_500, 7_125, 7_125, 0],
    );
    const settled = await liveLedger(patientId);
    assert.equal(settled.balance_cents, 36_625);
    assert.equal(settled.patient_due_cents, 36_625);
    assert.equal(settled.insurance_pending_cents, 0);
    assert.equal(settled.write_off_pending_cents, 0);
    assert.equal(settled.credit_cents, 0);
    const closed = await liveClaims(patientId);
    const closedPrimary = closed.claims.find((claim) => claim.claim_id === primary.claim_id);
    const closedFollow = closed.claims.find((claim) => claim.claim_id === follow.claim_id);
    assert.ok(closedPrimary && closedFollow);
    assert.equal(closedPrimary.held_write_off_cents, 0);
    assert.equal(closedFollow.held_write_off_cents, 0);
    const followSettled = new Map((await fieldsOf(['code', 'eob'])).map((row) => [row[0], row[1]]));
    assert.equal(followSettled.get(CROWN), 'Allowed $1450.00 · Write-off $270.00 · Paid $295.00 · Patient $295.00');
    assert.equal(followSettled.get(BUILDUP), 'Allowed $350.00 · Write-off $65.00 · Paid $71.25 · Patient $71.25');
    await page.press('k');
    await expect(page.getByTestId('claim-row').first()).toHaveAttribute('data-highlighted', 'true');
    const primarySettled = new Map((await fieldsOf(['code', 'eob'])).map((row) => [row[0], row[1]]));
    assert.equal(primarySettled.get(CROWN), 'Allowed $1180.00 · Write-off $270.00 · Paid $590.00 · Patient $590.00');
    assert.equal(primarySettled.get(BUILDUP), 'Allowed $285.00 · Write-off $65.00 · Paid $142.50 · Patient $142.50');
    await page.press('Escape');
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $366.25 · Awaiting insurance $0.00 · Credit $0.00');
    const insurance = page.locator('[data-testid="ledger-row"][data-kind="Insurance payment"]');
    await expect(insurance).toHaveCount(4);
    const payers: Array<string | null> = [];
    for (let index = 0; index < 4; index += 1) payers.push(await insurance.nth(index).attribute('data-payer'));
    const tenders = await page.locator('[data-testid="ledger-row"][data-kind="Insurance payment"] [data-field="tender"]').allTextContents();
    assert.deepEqual(payers, ['Delta', 'Delta', 'Aetna', 'Aetna']);
    assert.deepEqual(tenders, ['Delta · Check', 'Delta · Check', 'Aetna · Check', 'Aetna · Check']);
    assert.equal(await page.locator('[data-testid="ledger-row"][data-kind="Charge"]').first().attribute('data-payer'), '');
    const writeOff = page.locator('[data-testid="ledger-row"][data-kind="Write-off"]');
    await expect(writeOff).toHaveCount(2);
    const codes = await page.locator('[data-testid="ledger-row"][data-kind="Write-off"] [data-field="code"]').allTextContents();
    const amounts = await page.locator('[data-testid="ledger-row"][data-kind="Write-off"] [data-field="amount"]').allTextContents();
    assert.deepEqual(
      codes.map((code, index) => [code, amounts[index]] as [string, string]).sort(byCode),
      [
        [BUILDUP, '$65.00'],
        [CROWN, '$270.00'],
      ],
    );
    assert.equal(amounts.reduce((total, text) => total + shownCents(text), 0), 33_500);
    const posted = settled.rows.filter((row) => row.kind === 'write_off');
    assert.equal(posted.length, 2);
    assert.deepEqual(
      posted
        .map((row) => {
          assert.equal(typeof row.code, 'string');
          return [row.code, row.amount_cents] as [string, number];
        })
        .sort(byCode),
      [
        [BUILDUP, 6_500],
        [CROWN, 27_000],
      ],
    );
    assert.equal(posted[0].entry_id, posted[1].entry_id);
    assert.equal(posted.reduce((total, row) => total + row.amount_cents, 0), 33_500);
    assert.deepEqual(
      [await writeOff.nth(0).attribute('data-entry-id'), await writeOff.nth(1).attribute('data-entry-id')],
      [posted[0].entry_id, posted[0].entry_id],
    );
  });

  test('typing 700.00 then Enter twice on a follow claim names the held write-off and posts nothing', async () => {
    const { patientId, follow } = await heldFollow();
    await makeCurrent(patientId);
    await page.startKeyboardOnly();
    await openClaims();
    await page.press('j');
    await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-claim-id', follow.claim_id);
    const cursor = await page.fetchCursor();
    await keyFollowEob(follow, PAID_ABOVE_THE_BILLED);
    await expect(page.getByTestId('menu-title')).toHaveText(
      'Post EOB · Write-off $225.00 (held $335.00) · Insurance $771.25 · Patient $71.25 · Check',
    );
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    const requests = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && /\/api\/claims\/[^/]+\/eob$/.test(entry.url));
    assert.equal(requests.length, 0);
    const still = (await liveClaims(patientId)).claims.find((claim) => claim.claim_id === follow.claim_id);
    assert.ok(still);
    assert.equal(still.status, 'submitted');
    assert.equal(still.held_write_off_cents, 33_500);
    const ledger = await liveLedger(patientId);
    assert.equal(ledger.patient_due_cents, 0);
    assert.equal(ledger.insurance_pending_cents, 73_250);
    assert.equal(ledger.write_off_pending_cents, 33_500);
    assert.equal(ledger.balance_cents, 106_750);
  });

  test('posting the primary remittance by keys creates a follow claim billed for the patient liability with the primary paid and allowed amounts and not the write-off', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const patient = await patientWithClaims(SAME_DAY);
    await addAetnaSecondary(patient);
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await expect(page.getByTestId('claim-row')).toHaveCount(0);

    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
    await expect(page.locator('.row.hi .label')).toHaveText(`Delta · PPO · primary · ${DELTA_MEMBER}`);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Service date');
    await page.press('Enter');
    const day = shortDate(await shownDate());
    await expect(page.getByTestId('menu-title')).toHaveText(`Create a claim for ${day} · 2 procedures · $1800.00`);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
    await expect(page.getByTestId('claim-row')).toHaveCount(1);

    await page.press('s');
    await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');

    const primary = (await liveClaims(patient.patient_id)).claims[0];
    assert.equal(primary.carrier, 'Delta');
    assert.equal(primary.follows_claim_id, null);
    const remittance = primaryRemittance(primary.lines);
    const paidTotal = cents(remittance, (row) => row.paid);
    const patientTotal = cents(remittance, (row) => row.patient);
    const writeOffTotal = cents(remittance, (row) => row.writeOff);
    const feeTotal = cents(remittance, (row) => row.fee);
    const allowedTotal = cents(remittance, (row) => row.allowed);
    assert.equal(paidTotal, SCENARIO_PAID_CENTS);
    assert.equal(patientTotal, SCENARIO_PAID_CENTS);
    assert.equal(allowedTotal, SCENARIO_ALLOWED_CENTS);
    assert.equal(feeTotal, PROCEDURE_FEE_CENTS);
    assert.equal(writeOffTotal, feeTotal - allowedTotal);
    const byCode = new Map(remittance.map((row) => [row.code, row]));
    const crown = byCode.get(CROWN);
    const buildup = byCode.get(BUILDUP);
    assert.ok(crown && buildup);
    assert.equal(remittance.length, 2);
    const [shownName] = await page.getByTestId('claims-name').allTextContents();

    await page.press('e');
    for (const line of primary.lines) {
      const row = byCode.get(line.code);
      assert.ok(row);
      const title = lineTitle(line);
      await typeStep(`${title} · Allowed`, null);
      await typeStep(`${title} · Write-off`, null);
      await typeStep(`${title} · Paid`, typedDollars(row.paid));
      await typeStep(`${title} · Patient`, null);
    }
    await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
    await page.press('k');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Post EOB · Write-off ${formatCents(writeOffTotal)} · Insurance ${formatCents(paidTotal)} · Patient ${formatCents(patientTotal)} · Check · Write-off held for Aetna`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Posted EOB for ${shownName}: write-off ${formatCents(writeOffTotal)}, insurance ${formatCents(paidTotal)}, patient ${formatCents(patientTotal)}.`,
    );

    await expect(page.getByTestId('claim-row')).toHaveCount(2);
    const summaries = await page.locator('[data-testid="claim-row"] > span').allTextContents();
    assert.deepEqual(summaries, [
      `Primary · Delta · PPO · Closed · Fee ${formatCents(feeTotal)} · Allowed ${formatCents(allowedTotal)}`,
      `Secondary · Aetna · PPO · Created · Fee ${formatCents(feeTotal - paidTotal)} · Allowed ${formatCents(feeTotal)}`,
    ]);
    const primaryEob = new Map((await fieldsOf(['code', 'eob'])).map((row) => [row[0], row[1]]));
    assert.equal(primaryEob.size, 2);
    assert.equal(primaryEob.get(CROWN), heldEob(crown));
    assert.equal(primaryEob.get(BUILDUP), heldEob(buildup));
    await expect(page.locator('[data-testid="claim-line"] [data-field="primary-paid"]')).toHaveCount(0);

    await page.press('j');
    await expect(page.getByTestId('claim-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
    const serviceDates = primary.lines.map((line) => line.service_date).filter((date) => date !== '').sort();
    await expect(page.getByTestId('claim-link')).toHaveText(`Secondary to the Delta claim of ${shortDate(serviceDates[0])}`);
    await expect(page.getByTestId('claim-summary')).toHaveText(
      `Secondary · Aetna · PPO · Created · Fee ${formatCents(feeTotal - paidTotal)} · Allowed ${formatCents(feeTotal)}`,
    );
    await expect(page.getByTestId('claim-identifiers')).toContainText(`Member ${AETNA_MEMBER}`);
    const followLines = await fieldsOf(['code', 'fee', 'billed', 'held', 'allowed', 'primary-paid', 'primary-allowed']);
    const followByCode = new Map(followLines.map((row) => [row[0], row.slice(1)]));
    assert.deepEqual([...followByCode.keys()].sort(), [BUILDUP, CROWN]);
    assert.deepEqual(followByCode.get(CROWN), followCells(crown));
    assert.deepEqual(followByCode.get(BUILDUP), followCells(buildup));
  });
});

describe('keyboard-claims-recoupment', () => {
  const test = bindKeyboardTests(page);

  const CROWN = 'DEMO-CRN';

  const BUILDUP = 'DEMO-BLD';

  const ADULT_BIRTH = '1984-03-09';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const DELTA_MEMBER = 'MB-7721907';

  const DELTA_GROUP = 'GRP-6671';

  type Seed = { code: string; tooth: string; surfaces: string | null };

  type Json<T> = { status: number; body: T };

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

  async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await pageJson(page, path, init);
    return { status: response.status, body: response.body as T };
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function seedSubmittedClaim(
    seeds: Seed[],
  ): Promise<{ patient: RegisteredPatientPayload; officeId: string; claim: ClaimPayload }> {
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
    const delta = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(delta, 'no Delta PPO plan in the demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: delta.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: DELTA_MEMBER,
      group_number: DELTA_GROUP,
      ordinal: 'primary',
      effective_from: shiftDate(today, -30),
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: coverage,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(
      clinician,
      `/api/charts/${registered.body.chart_id}/procedure-codes`,
    );
    const commands = seeds.map((seed) => {
      const code = catalog.body.codes.find((entry) => entry.code === seed.code);
      assert.ok(code, `no ${seed.code} in the demo`);
      return {
        command: 'record_completed_procedure',
        input: {
          chart_id: registered.body.chart_id,
          procedure_code_id: code.id,
          service_date: today,
          provider_id: DENTIST_ID,
          office_id: officeId,
          target: { numbering_system: 'universal', tooth: seed.tooth, surfaces: seed.surfaces, region_kind: null, region: null },
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      };
    });
    const recorded = await asUser<unknown>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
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
    const before = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    const primaryCoverage = before.body.coverages.find((entry) => entry.ordinal === 'primary');
    assert.ok(primaryCoverage);
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${registered.body.patient_id}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: primaryCoverage.coverage_id,
        procedure_ids: before.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const cards = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    const claim = cards.body.claims[0];
    assert.ok(claim);
    return { patient: registered.body, officeId, claim };
  }

  async function seedPaidClaim(
    seeds: Seed[],
    paidByCode: Record<string, number>,
  ): Promise<{ patient: RegisteredPatientPayload; officeId: string; claimId: string; procedureIds: Record<string, string> }> {
    const billing = await sessionFor(DEMO_USERS.billing);
    const { patient, officeId, claim } = await seedSubmittedClaim(seeds);
    const lines = claim.lines.map((line: ClaimLinePayload) => {
      const paid = paidByCode[line.code];
      assert.ok(paid !== undefined);
      const writeOff = line.fee_cents - line.allowed_cents;
      return {
        procedure_id: line.procedure_id,
        allowed_cents: line.allowed_cents,
        write_off_cents: writeOff,
        paid_cents: paid,
        patient_cents: line.allowed_cents - paid,
        open_cents: 0,
      };
    });
    const posted = await asUser<unknown>(billing, `/api/claims/${claim.claim_id}/eob`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), office_id: officeId, method: 'check', lines },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    const procedureIds = Object.fromEntries(claim.lines.map((line: ClaimLinePayload) => [line.code, line.procedure_id]));
    return { patient, officeId, claimId: claim.claim_id, procedureIds };
  }

  async function makeCurrent(patientId: string): Promise<void> {
    await page.open(`/#patient=${patientId}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  }

  async function openClaims(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'p', 'm']);
    await expect(page.getByTestId('claims-card')).toBeVisible();
  }

  async function openLedger(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-header')).toBeVisible();
  }

  async function typeStep(title: string, text: string | null): Promise<void> {
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
    await page.press('Enter');
  }

  test('W9-05: keyboard b on a paid claim posts a $120.00 recoupment, lists it on the ledger with reason, raises patient balance and updates day sheet refunds', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const { patient, officeId, claimId, procedureIds } = await seedPaidClaim(
      [
        { code: CROWN, tooth: '14', surfaces: null },
        { code: BUILDUP, tooth: '14', surfaces: 'MO' },
      ],
      { [CROWN]: 59_000, [BUILDUP]: 14_250 },
    );
    const manager = await sessionFor(DEMO_USERS.manager);
    const beforeSheet = await asUser<DaySheetPayload>(manager, `/api/day-sheet?office_id=${officeId}`);
    assert.equal(beforeSheet.status, 200);
    const beforeRefundTotal = beforeSheet.body.refunds.total_cents;
    const beforeCheckRefund = beforeSheet.body.refunds.lines.find((line) => line.tender === 'check')?.cents ?? 0;

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');

    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Line to recoup');
    const crownOption = page.getByTestId(`menu-row-${procedureIds[CROWN]}`);
    await expect(crownOption).toBeVisible();
    await expect(crownOption).toContainText(`${CROWN} 14 · $590.00 paid`);
    const crownKey = (await crownOption.locator('.key').text()).trim();
    assert.ok(crownKey);
    await page.press(crownKey);

    await typeStep(`${CROWN} 14 · Amount`, '120.00');
    await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
    await page.press('k');
    await typeStep('Reason for the recoupment', 'Duplicate payment takeback');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Recoup $120.00 from Delta on ${CROWN} 14 · Check · Duplicate payment takeback`,
    );
    await page.press('Enter');

    await expect(page.getByTestId('registration-toast')).toContainText('Posted $120.00 insurance recoupment by Check');
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');

    const afterClaims = await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`);
    assert.equal(afterClaims.status, 200);
    const updated = afterClaims.body.claims.find((entry) => entry.claim_id === claimId);
    assert.ok(updated);
    assert.equal(updated.lines.find((line) => line.code === CROWN)?.recoupable_cents, 47_000);
    assert.equal(updated.lines.find((line) => line.code === BUILDUP)?.recoupable_cents, 14_250);

    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $852.50 · Awaiting insurance $0.00 · Credit $0.00',
    );
    const recoupRow = page.locator('[data-testid="ledger-row"][data-kind="Insurance recoupment"]');
    await expect(recoupRow).toHaveCount(1);
    await expect(recoupRow.locator('[data-field="code"]')).toHaveText(CROWN);
    await expect(recoupRow.locator('[data-field="tooth"]')).toHaveText('14');
    await expect(recoupRow.locator('[data-field="tender"]')).toHaveText('Delta · Check');
    await expect(recoupRow.locator('[data-field="amount"]')).toHaveText('$120.00');
    await expect(recoupRow.locator('[data-field="reason"]')).toHaveText('Duplicate payment takeback');

    const afterSheet = await asUser<DaySheetPayload>(manager, `/api/day-sheet?office_id=${officeId}`);
    assert.equal(afterSheet.status, 200);
    assert.equal(afterSheet.body.refunds.total_cents, beforeRefundTotal + 12_000);
    const afterCheckRefund = afterSheet.body.refunds.lines.find((line) => line.tender === 'check')?.cents ?? 0;
    assert.equal(afterCheckRefund, beforeCheckRefund + 12_000);
  });

  test('single recoupable line skips line selection, Enter takes the full paid amount by EFT, and b refuses once recouped in full', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const { patient } = await seedPaidClaim([{ code: CROWN, tooth: '14', surfaces: null }], { [CROWN]: 25_000 });
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();

    await page.press('b');
    await typeStep(`${CROWN} 14 · Amount`, null);
    await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
    await page.press('e');
    await typeStep('Reason for the recoupment', 'Retroactive eligibility termination');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Recoup $250.00 from Delta on ${CROWN} 14 · EFT · Retroactive eligibility termination`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toContainText('Posted $250.00 insurance recoupment by EFT');

    const cursor = (await page.fetchLog()).length;
    await page.press('b');
    await expect(page.getByTestId('registration-toast')).toHaveText(NOTHING_TO_RECOUP);
    const sent = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST');
    assert.deepEqual(sent, []);
  });

  const UNPOSTED_STATUS = 'Unapplied: un-posted from a claim: ';

  async function payerPayments(): Promise<ReportPayload> {
    const manager = await sessionFor(DEMO_USERS.manager);
    const read = await asUser<ReportPayload>(manager, '/api/reports/unapplied_payments');
    assert.equal(read.status, 200, JSON.stringify(read.body));
    return read.body;
  }

  async function receivableAging(): Promise<ReportPayload> {
    const manager = await sessionFor(DEMO_USERS.manager);
    const read = await asUser<ReportPayload>(manager, '/api/reports/ar_aging');
    assert.equal(read.status, 200, JSON.stringify(read.body));
    return read.body;
  }

  function totalAt(report: ReportPayload, index: number): number {
    assert.ok(report.totals !== null);
    return Number(report.totals[index]);
  }

  async function unpostThrough(claimId: string, reason: string): Promise<Json<{ error?: string; message?: string }>> {
    const billing = await sessionFor(DEMO_USERS.billing);
    return asUser(billing, `/api/claims/${claimId}/unpost-payment`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), reason },
    });
  }

  async function shownReportRows(): Promise<Record<string, string[]>> {
    const rows = await page.evalScript(
      `Object.fromEntries(Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => [row.getAttribute('data-key'), Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent)]))`,
    );
    return rows.result as Record<string, string[]>;
  }

  test('W9-07: x un-posts the payer payment with a reason and Payer payments lists it Unapplied with that reason', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const { patient, officeId, claimId } = await seedPaidClaim(
      [
        { code: CROWN, tooth: '14', surfaces: null },
        { code: BUILDUP, tooth: '14', surfaces: 'MO' },
      ],
      { [CROWN]: 59_000, [BUILDUP]: 14_250 },
    );
    const reason = `Posted to the wrong patient ${digits(5)}`;
    const owed = await api<LedgerPayload>(`/api/patients/${patient.patient_id}/ledger`);
    assert.equal(owed.body.patient_due_cents, 73_250);
    const paymentsBefore = await payerPayments();
    const agingBefore = await receivableAging();
    assert.equal(paymentsBefore.rows.some((row) => String(row.cells[7]).startsWith(UNPOSTED_STATUS)), false);

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');
    const card = (await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`)).body.claims[0];
    assert.deepEqual(card.allowed_actions, ['unpost_payment']);

    await page.press('x');
    await typeStep('Reason for un-posting', '   ');
    await expect(page.getByTestId('registration-toast')).toHaveText('A reason is required.');
    assert.equal((await payerPayments()).rows.filter((row) => String(row.cells[7]).startsWith(UNPOSTED_STATUS)).length, 0);
    const blank = await unpostThrough(claimId, '   ');
    assert.equal(blank.status, 409);
    assert.deepEqual(blank.body, { error: 'unpost_reason_required', message: 'A reason is required.' });
    assert.equal((await payerPayments()).rows.filter((row) => String(row.cells[7]).startsWith(UNPOSTED_STATUS)).length, 0);
    assert.deepEqual((await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`)).body.claims[0].allowed_actions, ['unpost_payment']);

    await page.press('x');
    await typeStep('Reason for un-posting', reason);
    await expect(page.getByTestId('menu-title')).toHaveText(
      'Un-post $732.50 paid by Delta on this claim? It moves to Unapplied payer funds.',
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toContainText('Un-posted $732.50 paid by Delta for');
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');

    const after = (await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`)).body.claims[0];
    assert.equal(after.claim_id, claimId);
    assert.deepEqual(after.allowed_actions, []);
    assert.deepEqual(after.lines.map((line) => [line.code, line.recoupable_cents]).sort(), [[BUILDUP, 0], [CROWN, 0]]);
    assert.deepEqual(after.lines.map((line) => line.eob?.paid).sort(), [14_250, 59_000]);

    const cursor = (await page.fetchLog()).length;
    await page.press('x');
    await expect(page.getByTestId('registration-toast')).toHaveText(NOT_ALLOWED_FOR_CLAIM);
    await page.press('b');
    await expect(page.getByTestId('registration-toast')).toHaveText(NOTHING_TO_RECOUP);
    assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
    const again = await unpostThrough(claimId, reason);
    assert.equal(again.status, 409);
    assert.deepEqual(again.body, { error: 'no_payer_payment_stands', message: 'No payer payment stands on this claim.' });

    const ledger = await api<LedgerPayload>(`/api/patients/${patient.patient_id}/ledger`);
    assert.equal(ledger.body.balance_cents, 146_500);
    assert.equal(ledger.body.patient_due_cents, 146_500);
    assert.equal(ledger.body.insurance_pending_cents, 0);
    assert.deepEqual(
      ledger.body.rows.filter((entry) => entry.kind === 'insurance_unposted').map((entry) => [entry.payer, entry.tender, entry.amount_cents, entry.reason]).sort(),
      [
        ['Delta', 'check', 14_250, reason],
        ['Delta', 'check', 59_000, reason],
      ],
    );

    await page.press('Escape');
    await expect(page.getByTestId('claims-card')).toHaveCount(0);
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $1465.00 · Awaiting insurance $0.00 · Credit $0.00');
    const unposted = page.locator('[data-testid="ledger-row"][data-kind="Insurance payment un-posted"]');
    await expect(unposted).toHaveCount(2);
    const shownUnposted = await Promise.all(
      ['code', 'tooth', 'tender', 'amount', 'reason'].map((field) => unposted.locator(`[data-field="${field}"]`).allTextContents()),
    );
    assert.deepEqual(
      shownUnposted[0].map((_, index) => shownUnposted.map((column) => column[index])).sort(),
      [
        [BUILDUP, '14', 'Delta · Check', '$142.50', reason],
        [CROWN, '14', 'Delta · Check', '$590.00', reason],
      ],
    );
    await expect(page.locator('[data-testid="ledger-row"][data-kind="Insurance payment"]')).toHaveCount(2);
    const statementKinds = await page.locator('[data-testid="statement-row"] [data-field="kind"]').allTextContents();
    assert.equal(statementKinds.filter((kind) => kind === 'Insurance payment un-posted').length, 2);
    assert.equal(statementKinds.filter((kind) => kind === 'Insurance payment').length, 2);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);

    const aging = await receivableAging();
    assert.equal(totalAt(aging, 4) - totalAt(agingBefore, 4), 73_250);
    assert.equal(totalAt(aging, 1) - totalAt(agingBefore, 1), 73_250);

    const payments = await payerPayments();
    const listed = payments.rows.filter((row) => String(row.cells[7]) === `${UNPOSTED_STATUS}${reason}`);
    assert.equal(listed.length, 1);
    const [row] = listed;
    assert.deepEqual(row.cells.slice(0, 1).concat(row.cells.slice(2)), ['Delta', 'check', 73_250, 0, 0, 73_250, `${UNPOSTED_STATUS}${reason}`]);
    assert.equal(totalAt(payments, 3), totalAt(paymentsBefore, 3));
    assert.equal(totalAt(payments, 4), totalAt(paymentsBefore, 4) - 73_250);
    assert.equal(totalAt(payments, 6), totalAt(paymentsBefore, 6) + 73_250);
    assert.ok(officeId);

    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 't', 'm']);
    await expect(page.getByTestId('report-title')).toHaveText('Payer payments');
    const shown = (await shownReportRows())[row.key];
    assert.deepEqual(shown, [
      'Delta',
      shortDate(String(row.cells[1])),
      'check',
      '$732.50',
      '$0.00',
      '0',
      '$732.50',
      `${UNPOSTED_STATUS}${reason}`,
    ]);
  });

  test('x is refused on a claim the payer took part of the payment back from, the server refuses it too, and nothing is posted', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const { patient, claimId, procedureIds } = await seedPaidClaim(
      [
        { code: CROWN, tooth: '14', surfaces: null },
        { code: BUILDUP, tooth: '14', surfaces: 'MO' },
      ],
      { [CROWN]: 59_000, [BUILDUP]: 14_250 },
    );
    const billing = await sessionFor(DEMO_USERS.billing);
    const takeback = await asUser<unknown>(billing, `/api/claims/${claimId}/recoupments`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        procedure_id: procedureIds[CROWN],
        amount_cents: 12_000,
        method: 'check',
        reason: 'Duplicate payment takeback',
      },
    });
    assert.equal(takeback.status, 200, JSON.stringify(takeback.body));
    const paymentsBefore = await payerPayments();

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    const cursor = (await page.fetchLog()).length;
    await page.press('x');
    await expect(page.getByTestId('registration-toast')).toHaveText(NOT_ALLOWED_FOR_CLAIM);
    assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);

    const refused = await unpostThrough(claimId, 'Posted to the wrong patient');
    assert.equal(refused.status, 409);
    assert.deepEqual(refused.body, {
      error: 'payment_already_recouped',
      message: 'The payer already took part of this payment back, so it cannot be un-posted.',
    });
    const paymentsAfter = await payerPayments();
    assert.deepEqual(paymentsAfter.totals, paymentsBefore.totals);
  });

  test('x un-posts both payments a claim was paid in, naming their sum, and Payer payments lists each receipt Unapplied with the reason', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const { patient, officeId, claim } = await seedSubmittedClaim([
      { code: CROWN, tooth: '14', surfaces: null },
      { code: BUILDUP, tooth: '14', surfaces: 'MO' },
    ]);
    const billing = await sessionFor(DEMO_USERS.billing);
    const firstPaid: Record<string, number> = { [CROWN]: 30_000, [BUILDUP]: 10_000 };
    const firstPatient: Record<string, number> = { [CROWN]: 20_000, [BUILDUP]: 10_000 };
    const eob = async (lines: unknown[]): Promise<EobPostedPayload> => {
      const posted = await asUser<EobPostedPayload>(billing, `/api/claims/${claim.claim_id}/eob`, {
        method: 'POST',
        body: { idempotency_key: crypto.randomUUID(), office_id: officeId, method: 'check', lines },
      });
      assert.equal(posted.status, 200, JSON.stringify(posted.body));
      return posted.body;
    };
    const first = await eob(
      claim.lines.map((line) => ({
        procedure_id: line.procedure_id,
        allowed_cents: line.allowed_cents,
        write_off_cents: line.fee_cents - line.allowed_cents,
        paid_cents: firstPaid[line.code],
        patient_cents: firstPatient[line.code],
        open_cents: line.allowed_cents - firstPaid[line.code] - firstPatient[line.code],
      })),
    );
    const second = await eob(
      claim.lines.map((line) => ({
        procedure_id: line.procedure_id,
        allowed_cents: line.allowed_cents,
        write_off_cents: 0,
        paid_cents: line.allowed_cents - firstPaid[line.code] - firstPatient[line.code],
        patient_cents: 0,
        open_cents: 0,
      })),
    );
    assert.equal(first.paid_cents, 40_000);
    assert.equal(second.paid_cents, 76_500);
    assert.ok(first.receipt_id && second.receipt_id && first.receipt_id !== second.receipt_id);
    const reason = `Both remittances keyed to the wrong patient ${digits(5)}`;

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openClaims();
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');
    await page.press('x');
    await typeStep('Reason for un-posting', reason);
    await expect(page.getByTestId('menu-title')).toHaveText(
      'Un-post $1165.00 paid by Delta on this claim? It moves to Unapplied payer funds.',
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toContainText('Un-posted $1165.00 paid by Delta for');

    const payments = await payerPayments();
    const rows = [first.receipt_id, second.receipt_id].map((receiptId) => payments.rows.find((row) => row.key === receiptId));
    assert.ok(rows[0] && rows[1]);
    assert.deepEqual(
      rows.map((row) => row?.cells.slice(0, 1).concat(row.cells.slice(2))),
      [
        ['Delta', 'check', 40_000, 0, 0, 40_000, `${UNPOSTED_STATUS}${reason}`],
        ['Delta', 'check', 76_500, 0, 0, 76_500, `${UNPOSTED_STATUS}${reason}`],
      ],
    );
    const ledger = await api<LedgerPayload>(`/api/patients/${patient.patient_id}/ledger`);
    assert.equal(ledger.body.balance_cents, 116_500 + 30_000);
  });
});
