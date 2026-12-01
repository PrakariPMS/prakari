import assert from 'node:assert/strict';
import { after, beforeEach, describe } from 'node:test';
import type { AddCoverageRequest, ClaimLinePayload, ClaimPayload, CoverageAddedPayload, DaySheetPayload, EobPostedPayload, InsurancePlanPayload, LedgerPayload, PatientClaimsPayload, RegisteredPatientPayload, ReportPayload } from '../src/lib/api/types.ts';
import { monthAndDay } from '../src/lib/chart/labCase.ts';
import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-claims-held-payments', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-claims-held-payments', () => {
  const test = bindKeyboardTests(page);

  const CROWN = 'DEMO-CRN';
  const BUILDUP = 'DEMO-BLD';
  const ADULT_BIRTH = '1984-03-09';
  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
  const DELTA_MEMBER = 'MB-5521907';
  const DELTA_GROUP = 'GRP-4471';
  const PAID_BY_CODE: Record<string, number> = { [CROWN]: 59_000, [BUILDUP]: 14_250 };
  const SEEDS: Seed[] = [
    { code: CROWN, tooth: '14', surfaces: null },
    { code: BUILDUP, tooth: '14', surfaces: 'MO' },
  ];
  const UNPOSTED_STATUS = 'Unapplied: un-posted from a claim: ';
  const PAYMENT_PROMPT = 'Pay this EOB from';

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

  function typedDollars(cents: number): string {
    return `${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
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
  ): Promise<{ patient: RegisteredPatientPayload; officeId: string; claimId: string; receiptId: string }> {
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
    const posted = await asUser<EobPostedPayload>(billing, `/api/claims/${claim.claim_id}/eob`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), office_id: officeId, method: 'check', lines },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    assert.ok(posted.body.receipt_id);
    return { patient, officeId, claimId: claim.claim_id, receiptId: posted.body.receipt_id };
  }

  async function claimsOf(patientId: string): Promise<PatientClaimsPayload> {
    const billing = await sessionFor(DEMO_USERS.billing);
    const read = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patientId}/claims`);
    assert.equal(read.status, 200);
    return read.body;
  }

  async function ledgerOf(patientId: string): Promise<LedgerPayload> {
    const billing = await sessionFor(DEMO_USERS.billing);
    const read = await asUser<LedgerPayload>(billing, `/api/patients/${patientId}/ledger`);
    assert.equal(read.status, 200);
    return read.body;
  }

  async function managerRead<T>(path: string): Promise<T> {
    const manager = await sessionFor(DEMO_USERS.manager);
    const read = await asUser<T>(manager, path);
    assert.equal(read.status, 200, JSON.stringify(read.body));
    return read.body;
  }

  async function payerPayments(): Promise<ReportPayload> {
    return managerRead<ReportPayload>('/api/reports/unapplied_payments');
  }

  async function daySheet(officeId: string): Promise<DaySheetPayload> {
    return managerRead<DaySheetPayload>(`/api/day-sheet?office_id=${officeId}`);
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

  async function unpostByKeys(patientId: string, reason: string): Promise<void> {
    await makeCurrent(patientId);
    await page.startKeyboardOnly();
    await openClaims();
    await page.press('x');
    await typeStep('Reason for un-posting', reason);
    await expect(page.getByTestId('menu-title')).toHaveText('Un-post $732.50 paid by Delta on this claim? It moves to Unapplied payer funds.');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toContainText('Un-posted $732.50 paid by Delta for');
  }

  async function keyEobUntilPaymentStep(patientId: string, paidByCode: Record<string, number>): Promise<void> {
    await makeCurrent(patientId);
    await page.startKeyboardOnly();
    await openClaims();
    await expect(page.getByTestId('claim-summary')).toContainText('Submitted');
    await page.press('e');
    for (const line of (await claimsOf(patientId)).claims[0].lines) {
      const title = lineTitle(line);
      await typeStep(`${title} · Allowed`, null);
      await typeStep(`${title} · Write-off`, null);
      await typeStep(`${title} · Paid`, typedDollars(paidByCode[line.code]));
      await typeStep(`${title} · Patient`, null);
    }
    await expect(page.getByTestId('menu-title')).toHaveText(PAYMENT_PROMPT);
  }

  async function paymentChoices(): Promise<string[]> {
    return page.locator('.row .label').allTextContents();
  }

  async function reachCloseBlockers(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'd', 'c']);
    await expect(page.getByTestId('menu-title')).toContainText('Office day');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Close through');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toContainText('Close the books through');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toContainText('Not closed. Outstanding through');
  }

  function heldLabel(held: { method: string; received_on: string; remainder_cents: number }): string {
    return `Held: ${held.method === 'eft' ? 'EFT' : 'Check'}, ${monthAndDay(held.received_on)}, $${typedDollars(held.remainder_cents)} left`;
  }

  test('W9-07: x takes the payment off the wrong patient, the right patient is paid from the held payment by keys, both ledgers and the deposit read right, and the close shows the unapplied payment until it is applied', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const wrong = await seedPaidClaim(SEEDS, PAID_BY_CODE);
    const right = await seedSubmittedClaim(SEEDS);
    const reason = `Posted to the wrong patient ${digits(5)}`;
    const sheetBefore = await daySheet(wrong.officeId);
    const paymentsBefore = await payerPayments();
    const receiptRow = (report: ReportPayload) => report.rows.find((row) => row.key === wrong.receiptId);
    assert.deepEqual(receiptRow(paymentsBefore)?.cells.slice(3, 8), [73_250, 73_250, 1, 0, 'Matched']);
    assert.equal((await ledgerOf(wrong.patient.patient_id)).balance_cents, 73_250);
    assert.equal((await ledgerOf(right.patient.patient_id)).balance_cents, 180_000);
    assert.deepEqual((await claimsOf(right.patient.patient_id)).claims[0].held_payments, []);

    await unpostByKeys(wrong.patient.patient_id, reason);
    assert.equal((await ledgerOf(wrong.patient.patient_id)).balance_cents, 146_500);
    assert.deepEqual(
      (await claimsOf(right.patient.patient_id)).claims[0].held_payments.map((held) => [held.receipt_id, held.method, held.remainder_cents]),
      [[wrong.receiptId, 'check', 73_250]],
    );
    assert.deepEqual(receiptRow(await payerPayments())?.cells.slice(3, 8), [73_250, 0, 0, 73_250, `${UNPOSTED_STATUS}${reason}`]);

    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await reachCloseBlockers();
    await expect(page.getByTestId('menu-row-unapplied_payer_money')).toContainText('1 payer payment, $732.50 unapplied');
    await page.press('m');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unapplied_payments');
    await expect(page.locator(`[data-testid="report-row"][data-key="${wrong.receiptId}"]`)).toContainText(`${UNPOSTED_STATUS}${reason}`);
    await page.press('Escape');

    await openDayBook(page, DEMO_USERS.billing);
    const held = (await claimsOf(right.patient.patient_id)).claims[0].held_payments[0];
    await keyEobUntilPaymentStep(right.patient.patient_id, PAID_BY_CODE);
    assert.deepEqual(await paymentChoices(), [heldLabel(held), 'New payment']);
    await expect(page.locator('.row.hi .label')).toHaveText(heldLabel(held));
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Post EOB · Write-off $335.00 · Insurance $732.50 · Patient $732.50 · From the held Check of ${monthAndDay(held.received_on)}`,
    );
    const [shownName] = await page.getByTestId('claims-name').allTextContents();
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50.`,
    );
    await expect(page.getByTestId('claim-summary')).toContainText('Closed');
    await page.press('Escape');
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $732.50 · Awaiting insurance $0.00 · Credit $0.00');
    const paymentRows = page.locator('[data-testid="ledger-row"][data-kind="Insurance payment"]');
    await expect(paymentRows).toHaveCount(2);
    assert.deepEqual((await paymentRows.locator('[data-field="amount"]').allTextContents()).sort(), ['$142.50', '$590.00']);
    assert.deepEqual(await paymentRows.locator('[data-field="tender"]').allTextContents(), ['Delta · Check', 'Delta · Check']);
    await page.press('Escape');

    assert.equal((await ledgerOf(right.patient.patient_id)).balance_cents, 73_250);
    assert.equal((await ledgerOf(right.patient.patient_id)).patient_due_cents, 73_250);
    assert.equal((await ledgerOf(wrong.patient.patient_id)).balance_cents, 146_500);
    assert.equal((await ledgerOf(wrong.patient.patient_id)).patient_due_cents, 146_500);
    assert.equal((await claimsOf(right.patient.patient_id)).claims[0].status, 'closed');
    assert.deepEqual((await claimsOf(right.patient.patient_id)).claims[0].held_payments, []);
    const paymentsAfter = await payerPayments();
    assert.equal(paymentsAfter.rows.length, paymentsBefore.rows.length);
    assert.deepEqual(receiptRow(paymentsAfter)?.cells.slice(3, 8), [73_250, 73_250, 1, 0, 'Matched']);
    assert.deepEqual(paymentsAfter.totals, paymentsBefore.totals);
    const sheetAfter = await daySheet(wrong.officeId);
    assert.equal(sheetAfter.undeposited_cents, sheetBefore.undeposited_cents);
    assert.deepEqual(sheetAfter.collections, sheetBefore.collections);

    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await reachCloseBlockers();
    await expect(page.getByTestId('menu-row-unapplied_payer_money')).toHaveCount(0);
    await page.press('Escape');
  });
});
