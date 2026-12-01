import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  BookAppointmentRequest,
  BookingAppointmentTypePayload,
  BookingSlotPayload,
  ChartEntryPayload,
  ChartNotePayload,
  ChartSummaryPayload,
  ClaimLinePayload,
  ClaimPayload,
  ClaimProblemPayload,
  ClosePeriodRequest,
  CoreCommandPayload,
  CoveragePayload,
  DaySheetPayload,
  DepositRequest,
  DocumentPayload,
  InsurancePlanPayload,
  LedgerPayload,
  LedgerRowPayload,
  OfficeProviderPayload,
  OpenPlannedItemPayload,
  OperatoryColumnPayload,
  PatientClaimsPayload,
  RebookAppointmentRequest,
  RegisterPatientRequest,
  RegistrationPayload,
  SummaryPlanItemPayload,
} from '../api/types.ts';
import { runRebook, type RebookFlow } from './booking.ts';
import { PROMPT_CONFIRM_SCAN, runScanInsuranceCard, type CardScanFlow } from './cardScan.ts';
import {
  runClose,
  runEob,
  runFix,
  runNewClaim,
  runRecoup,
  runRefuse,
  runSubmit,
  type CloseFlow,
  type EobFlow,
  type FixFlow,
  type NewClaimFlow,
  type RecoupFlow,
  type RefuseFlow,
  type SubmitFlow,
} from './claims.ts';
import { runCoverage, type CoverageFlow } from './coverage.ts';
import {
  closeOverview,
  depositSummary,
  runClosePeriod,
  runDeposit,
  type CloseFlow as PeriodCloseFlow,
  type CloseRead,
  type DepositFlow,
} from './dayEnd.ts';
import { runEmergencyVisit, type EmergencyFlow } from './emergency.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import { runAttachImage, type ImageFlow } from './images.ts';
import {
  runPayment,
  runRefund,
  runReverse,
  runSetUpPaymentPlan,
  runUnapply,
  type PaymentFlow,
  type ReverseFlow,
  type SetUpPaymentPlanFlow,
} from './ledger.ts';
import { runCorrect, runSign, runWrite, type NoteFlow } from './notes.ts';
import {
  runProviderOfRecord,
  runUpdateDetails,
  type ProviderFlow,
  type UpdateFlow,
} from './personDetails.ts';
import { runPredetermination, type PredeterminationFlow } from './predetermination.ts';
import {
  PROMPT_CONFIRM as PROMPT_PREDET_REQ_CONFIRM,
  PROMPT_NARRATIVE,
  runRequestPredetermination,
  type PredeterminationRequestFlow,
} from './predeterminationRequest.ts';
import {
  PROMPT_RECALL_INTERVAL,
  PROMPT_RECALL_MONTHS,
  PROMPT_SET_RECALL_PLAN,
  runRecallPlan,
  type RecallPlanFlow,
} from './recallPlan.ts';
import { runRegister, type RegisterFlow } from './register.ts';

const TODAY = '2026-11-11';
const TERMS_NOTE = "The plan's deductible, coinsurance or annual max is not on file.";

function claimLine(over: Partial<ClaimLinePayload> = {}): ClaimLinePayload {
  return {
    line_number: 1,
    procedure_id: 'proc-crown',
    code: 'DEMO-CRN',
    service_date: TODAY,
    tooth: '14',
    surfaces: null,
    region: null,
    provider: 'Dr. Naomi Abernathy',
    npi: '1234567890',
    fee_cents: 145_000,
    allowed_cents: 118_000,
    billed_cents: null,
    held_write_off_cents: null,
    expected_cents: null,
    expected_basis: { kind: 'unknown', note: TERMS_NOTE },
    open_cents: 0,
    recoupable_cents: 0,
    eob: null,
    ...over,
  };
}

function claimPayload(over: Partial<ClaimPayload> = {}): ClaimPayload {
  return {
    claim_id: 'claim-1',
    status: 'submitted',
    coverage_ordinal: 'primary',
    carrier: 'Delta',
    plan: 'PPO',
    submitted_at: `${TODAY} 15:00:00`,
    fee_cents: 180_000,
    allowed_cents: 146_500,
    billing: { billing_npi: '0987654321', tax_id: '84-1234567', place_of_service: '11' },
    identifiers: { member_id: 'MB-1', group_number: 'GRP-1', subscriber: 'Wren Ashdown', relationship: 'self' },
    lines: [
      claimLine(),
      claimLine({
        line_number: 2,
        procedure_id: 'proc-buildup',
        code: 'DEMO-BLD',
        surfaces: 'MO',
        fee_cents: 35_000,
        allowed_cents: 28_500,
      }),
    ],
    problems: [],
    refusal: null,
    allowed_actions: ['post_eob', 'close'],
    follows_claim_id: null,
    replaces_claim_id: null,
    next_carrier: null,
    held_write_off_cents: 0,
    refused_on: null,
    attachments: [],
    held_payments: [],
    ...over,
  };
}

function claimData(): PatientClaimsPayload {
  return {
    coverages: [
      {
        coverage_id: 'cov-1',
        ordinal: 'primary',
        carrier: 'Delta',
        plan: 'PPO',
        member_id: 'MB-1',
        group_number: null,
        effective_from: '2026-01-01',
        effective_to: null,
      },
    ],
    unclaimed: [
      {
        service_date: '2026-11-08',
        procedures: [
          { procedure_id: 'p-old', code: 'DEMO-BLD', tooth: '14', surfaces: 'MO', provider: 'Dr. Abernathy', fee_cents: 35_000 },
        ],
      },
      {
        service_date: TODAY,
        procedures: [
          { procedure_id: 'p-a', code: 'DEMO-CRN', tooth: '14', surfaces: null, provider: 'Dr. Abernathy', fee_cents: 145_000 },
          { procedure_id: 'p-b', code: 'DEMO-RCT', tooth: null, surfaces: null, provider: 'Dr. Abernathy', fee_cents: 50_000 },
        ],
      },
    ],
    claims: [claimPayload()],
  };
}

function claimProblem(over: Partial<ClaimProblemPayload> = {}): ClaimProblemPayload {
  return {
    code: 'tooth_missing',
    severity: 'error',
    line_number: 1,
    procedure_id: 'proc-crown',
    field: 'tooth',
    message: 'DEMO-CRN needs a tooth number.',
    suggested_codes: [],
    ...over,
  };
}

function chartEntry(id: string, over: Partial<ChartEntryPayload> = {}): ChartEntryPayload {
  return {
    id,
    stream: 'procedure',
    command_id: 'cmd',
    tooth: '14',
    surfaces: null,
    region_kind: null,
    region: null,
    kind: 'crown',
    material: null,
    label: 'Crown',
    status: 'completed',
    date: TODAY,
    provider: null,
    position: 0,
    undoable_by_reader: true,
    undo_command_id: null,
    allowed_actions: [],
    enter_in_error_refusal: null,
    ...over,
  };
}

function ledgerRow(over: Partial<LedgerRowPayload>): LedgerRowPayload {
  return {
    kind: 'charge',
    occurred_on: TODAY,
    code: null,
    tooth: null,
    surfaces: null,
    provider: null,
    tender: null,
    payer: null,
    amount_cents: 0,
    procedure_id: null,
    receipt_id: null,
    allocation_id: null,
    entry_id: 'entry',
    refundable_cents: null,
    reason: null,
    entry_state: 'standing',
    reverses_id: null,
    allowed_actions: [],
    entry_total_cents: 0,
    ...over,
  };
}

function ledgerPayload(rows: LedgerRowPayload[], payment_plan: LedgerPayload['payment_plan'] = null): LedgerPayload {
  return {
    responsible_person_id: 'person-1',
    balance_cents: 0,
    patient_due_cents: 0,
    insurance_pending_cents: 0,
    write_off_pending_cents: 0,
    insurance_estimate_cents: 0,
    write_off_estimate_cents: 0,
    insurance_estimate_basis: null,
    pending_claims: [],
    credit_cents: 0,
    uncharged: [],
    rows,
    payment_plan,
  };
}

function daySheetPayload(): DaySheetPayload {
  return {
    office_id: 'office-1',
    day: TODAY,
    closed: false,
    closed_through: null,
    production: { total_cents: 0, lines: [] },
    adjustments: { total_cents: 0, lines: [] },
    collections: {
      total_cents: 625_500,
      lines: [
        { tender: 'card', count: 2, cents: 500_000 },
        { tender: 'hsa', count: 1, cents: 125_500 },
      ],
    },
    refunds: { total_cents: 0, lines: [] },
    deposits: { total_cents: 0, lines: [] },
    corrections: { total_cents: 0, lines: [] },
    net_production_cents: 0,
    undeposited_cents: 625_500,
    bank_undeposited_cents: 125_500,
    card_undeposited_cents: 500_000,
  };
}

function chartNote(over: Partial<ChartNotePayload> = {}): ChartNotePayload {
  return {
    id: 'note-1',
    body: 'S: Pain on 14\nO: Fracture',
    revision_event_id: 'rev-1',
    revision_hash: 'hash-1',
    recorded_at: `${TODAY} 09:00:00`,
    author_name: 'Dr. Cole',
    provider_name: 'Dr. Cole',
    appointment_id: 'visit-1',
    teeth: ['14'],
    procedure_ids: [],
    signed: null,
    allowed_actions: ['sign', 'correct'],
    revisions: [],
    ...over,
  };
}

describe('held keys stop before claims writes', () => {
  const filingLimit = claimProblem({
    code: 'filing_limit_passed',
    severity: 'warning',
    line_number: null,
    procedure_id: null,
    field: null,
    message: 'This claim is 197 days old, outside the 90-day filing limit.',
  });
  const codeProblem = claimProblem({
    code: 'code_not_effective',
    line_number: 2,
    procedure_id: 'proc-buildup',
    field: 'code',
    suggested_codes: ['DEMO-OLD', 'DEMO-ALT'],
  });
  const chartEntries = [chartEntry('proc-crown'), chartEntry('proc-buildup', { surfaces: 'MO' })];

  it('new claim stops at its summary with no claim created', async () => {
    const guard = guardedMenu();
    const created: unknown[] = [];
    const flow: NewClaimFlow = {
      menu: guard.menu as NewClaimFlow['menu'],
      data: claimData(),
      documents: async () => [],
      create: async (body) => {
        created.push(body);
        return { claim_id: 'claim-new' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runNewClaim(flow), () => created, 'Create a claim for Nov 8, 2026 · 1 procedure · $350.00');
  });

  it('submit stops at its question with nothing submitted', async () => {
    const guard = guardedMenu();
    const submitted: unknown[] = [];
    const flow: SubmitFlow = {
      menu: guard.menu as SubmitFlow['menu'],
      claim: claimPayload({ status: 'created', allowed_actions: ['submit'] }),
      submit: async (body) => {
        submitted.push(body);
        return { event_id: 'event-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runSubmit(flow), () => submitted, 'Submit to Delta · PPO on paper?');
  });

  it('submit with a warning stops at its question after the override reason with nothing submitted', async () => {
    const guard = guardedMenu();
    const submitted: unknown[] = [];
    const flow: SubmitFlow = {
      menu: guard.menu as SubmitFlow['menu'],
      claim: claimPayload({ status: 'created', allowed_actions: ['submit'], problems: [filingLimit] }),
      submit: async (body) => {
        submitted.push(body);
        return { event_id: 'event-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runSubmit(flow), () => submitted, 'Submit to Delta · PPO on paper?');
  });

  function fixFlow(guard: ReturnType<typeof guardedMenu>, problems: ClaimProblemPayload[], revised: unknown[]): FixFlow {
    return {
      menu: guard.menu as FixFlow['menu'],
      claim: claimPayload({ status: 'created', allowed_actions: ['submit'], problems }),
      chartId: 'chart-1',
      entries: async () => chartEntries,
      revise: async (chartId, command) => {
        revised.push({ chartId, command });
      },
    };
  }

  it('fix stops at the reason after a typed tooth with nothing revised', async () => {
    const guard = guardedMenu();
    const revised: unknown[] = [];
    const flow = fixFlow(guard, [claimProblem({ procedure_id: 'proc-buildup', line_number: 2 })], revised);
    await assertStopsBeforeWrites(guard, () => runFix(flow), () => revised, 'Line 2 DEMO-BLD · Reason for the correction');
  });

  it('fix stops at the reason after typed surfaces with nothing revised', async () => {
    const guard = guardedMenu();
    const revised: unknown[] = [];
    const flow = fixFlow(guard, [claimProblem({ field: 'surfaces' })], revised);
    await assertStopsBeforeWrites(guard, () => runFix(flow), () => revised, /Reason for the correction$/);
  });

  it('fix stops at the reason after a suggested code with nothing revised', async () => {
    const guard = guardedMenu();
    const revised: unknown[] = [];
    const flow = fixFlow(guard, [codeProblem], revised);
    await assertStopsBeforeWrites(guard, () => runFix(flow), () => revised, 'Line 2 DEMO-BLD · Reason for the correction');
  });

  it('fix stops at the reason after picking a draft line and tooth, surfaces, quadrant or code with nothing revised', async () => {
    for (const field of ['tooth', 'surfaces', 'quadrant', 'code'] as const) {
      const guard = guardedMenu({ 'Line 1 DEMO-CRN · Field': field });
      const revised: unknown[] = [];
      const flow = fixFlow(guard, [], revised);
      await assertStopsBeforeWrites(guard, () => runFix(flow), () => revised, 'Line 1 DEMO-CRN · Reason for the correction');
    }
  });

  it('post EOB stops at its totals with nothing posted', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const flow: EobFlow = {
      menu: guard.menu as EobFlow['menu'],
      claim: claimPayload(),
      officeId: 'office-1',
      post: async (body) => {
        posted.push(body);
        return { receipt_id: 'receipt-1', write_off_cents: 0, paid_cents: 0, patient_cents: 0 };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runEob(flow), () => posted, /^Post EOB/);
  });

  it('payer refusal stops at its confirm with nothing recorded', async () => {
    const guard = guardedMenu();
    const rejected: unknown[] = [];
    const denied: unknown[] = [];
    const perms = ['claim.prepare', 'claim.adjudicate'];
    const flow: RefuseFlow = {
      menu: guard.menu as RefuseFlow['menu'],
      claim: claimPayload({ allowed_actions: ['reject', 'deny'] }),
      today: '2026-11-16',
      permissions: perms,
      officePermissions: perms,
      reject: async (body) => {
        rejected.push(body);
        return { event_id: 'e1' };
      },
      deny: async (body) => {
        denied.push(body);
        return { event_id: 'e2' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runRefuse(flow), () => [...rejected, ...denied], /^Payer refused/);
  });

  it('close stops at its confirm with nothing closed', async () => {
    const guard = guardedMenu();
    const closed: unknown[] = [];
    const flow: CloseFlow = {
      menu: guard.menu as CloseFlow['menu'],
      claim: claimPayload(),
      close: async (body) => {
        closed.push(body);
        return { event_id: 'e1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runClose(flow), () => closed, /^Close/);
  });

  it('recoupment stops at its confirmation before posting', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const target = claimPayload({
      status: 'closed',
      allowed_actions: [],
      lines: [claimLine({ procedure_id: 'proc-crown', code: 'D2740', tooth: '14', recoupable_cents: 59_000 })],
    });
    const flow: RecoupFlow = {
      claim: target,
      menu: guard.menu as RecoupFlow['menu'],
      post: async (body) => {
        posted.push(body);
        return { recoupment_id: 'rec-1', entry_id: 'ent-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runRecoup(flow), () => posted, /^Recoup /);
  });
});

describe('held keys stop before coverage writes', () => {
  const plans: InsurancePlanPayload[] = [
    {
      insurance_plan_id: 'plan-delta',
      name: 'PPO 80',
      carrier_id: 'carrier-delta',
      carrier_name: 'Delta Dental',
      plan_kind: 'ppo',
      monthly_capitation_cents: null,
      is_medicaid: false,
    },
    {
      insurance_plan_id: 'plan-cigna',
      name: 'DHMO',
      carrier_id: 'carrier-cigna',
      carrier_name: 'Cigna',
      plan_kind: 'ppo',
      monthly_capitation_cents: null,
      is_medicaid: false,
    },
  ];

  function coverageFlow(guard: ReturnType<typeof guardedMenu>, posted: unknown[], created: unknown[]): CoverageFlow {
    let keys = 0;
    return {
      today: TODAY,
      patientPersonId: 'person-patient',
      menu: guard.menu as CoverageFlow['menu'],
      findPersons: async () => [],
      createPerson: async (body) => {
        created.push(body);
        return { person_id: 'person-new' };
      },
      plans: async () => plans,
      suggestOrder: async () => ({
        suggested_ordinal: null,
        reason: null,
        swap_existing_primary_plan_name: null,
      }),
      addCoverage: async (body) => {
        posted.push(body);
        return { coverage_id: 'coverage-1' };
      },
      newKey: () => `key-${(keys += 1)}`,
    };
  }

  it('insurance stops at the order step with no coverage added', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const created: unknown[] = [];
    const flow = coverageFlow(guard, posted, created);
    await assertStopsBeforeWrites(guard, () => runCoverage(flow), () => [...posted, ...created], 'Order');
  });

  it('insurance with a new subscriber stops at that persons mobile before the person is created', async () => {
    const guard = guardedMenu({ Subscriber: 'new' });
    const posted: unknown[] = [];
    const created: unknown[] = [];
    const flow = coverageFlow(guard, posted, created);
    await assertStopsBeforeWrites(guard, () => runCoverage(flow), () => [...posted, ...created], 'New person mobile');
  });

  function cardScanFlow(guard: ReturnType<typeof guardedMenu>, posted: unknown[], created: unknown[]): CardScanFlow {
    let keys = 0;
    const registration: RegistrationPayload = {
      patient_id: 'patient-1',
      person_id: 'person-patient',
      display_name: 'Marisol Vega',
      birth_date: '1986-04-12',
      mobile_phone: '5551234567',
      email: null,
      chart_number: 'C-1001',
      home_office_id: 'off-1',
      preferred_name: null,
      sex: null,
      language: null,
      interpreter_needed: false,
      provider_of_record: null,
      responsible_party: null,
      coverage: [],
      recall_plan: { interval_months: 6, kind: 'prophy' },
    };
    return {
      today: TODAY,
      patientName: 'Marisol Vega',
      menu: guard.menu as CardScanFlow['menu'],
      findPersons: async () => [],
      createPerson: async (body) => {
        created.push(body);
        return { person_id: 'person-new' };
      },
      files: async () => ['chart-1/card-front.png'],
      plans: async () => plans,
      registration: async () => registration,
      suggestOrder: async () => ({
        suggested_ordinal: null,
        reason: null,
        swap_existing_primary_plan_name: null,
      }),
      scanCard: async (body) => {
        posted.push(body);
        return { coverage_id: 'coverage-2', document_id: 'doc-1' };
      },
      onScanned: () => undefined,
      newKey: () => `key-${(keys += 1)}`,
    };
  }

  it('scan insurance card stops at the confirm step with no card scanned', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const created: unknown[] = [];
    const flow = cardScanFlow(guard, posted, created);
    await assertStopsBeforeWrites(
      guard,
      () => runScanInsuranceCard(flow),
      () => [...posted, ...created],
      PROMPT_CONFIRM_SCAN,
    );
  });

  it('scan insurance card with a new subscriber stops at that persons mobile before the person is created', async () => {
    const guard = guardedMenu({ Subscriber: 'new' });
    const posted: unknown[] = [];
    const created: unknown[] = [];
    const flow = cardScanFlow(guard, posted, created);
    await assertStopsBeforeWrites(
      guard,
      () => runScanInsuranceCard(flow),
      () => [...posted, ...created],
      'New person mobile',
    );
  });
});

describe('held keys stop before day-end writes', () => {
  const balances = [
    { office: 'Main', undepositedCents: 12_000 },
    { office: 'East', undepositedCents: null },
  ];

  it('deposit stops at its summary with nothing deposited', async () => {
    const guard = guardedMenu();
    const sent: DepositRequest[] = [];
    const flow: DepositFlow = {
      menu: guard.menu as DepositFlow['menu'],
      sheet: daySheetPayload(),
      deposit: async (body) => {
        sent.push(body);
        return { entry_id: 'entry-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runDeposit(flow), () => sent, depositSummary(125_500, 125_500, null));
  });

  it('close the books stops at its overview with nothing closed', async () => {
    const guard = guardedMenu();
    const sent: ClosePeriodRequest[] = [];
    const flow: PeriodCloseFlow = {
      menu: guard.menu as PeriodCloseFlow['menu'],
      today: TODAY,
      read: async (): Promise<CloseRead> => ({ closedThrough: '2026-11-09', offices: balances }),
      close: async (body) => {
        sent.push(body);
        return { closed_through: body.through };
      },
      officeName: (id) => id,
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runClosePeriod(flow), () => sent, closeOverview('2026-11-09', TODAY, balances));
  });
});

describe('held keys stop before emergency visit writes', () => {
  const toothache: BookingAppointmentTypePayload = {
    id: 'toothache-type',
    name: 'Toothache',
    color: '#fde8ea',
    provider_role: null,
    default_minutes: 40,
    exam_minutes: null,
    is_emergency: true,
    operatory_ids: [],
  };
  const trauma: BookingAppointmentTypePayload = {
    ...toothache,
    id: 'trauma-type',
    name: 'Trauma',
    default_minutes: 55,
  };
  const hart = { id: 'hart', name: 'Amy Hart, DDS' };
  const ito = { id: 'ito', name: 'Ben Ito, DDS' };
  const chair = (id: string): OperatoryColumnPayload => ({
    id,
    name: `Chair ${id}`,
    kind: 'chair',
    available_minutes: 480,
    open_minutes: 480,
  });

  function emergencyFlow(
    guard: ReturnType<typeof guardedMenu>,
    bodies: BookAppointmentRequest[],
    over: { types?: BookingAppointmentTypePayload[]; providers?: typeof hart[]; operatories?: OperatoryColumnPayload[] } = {},
  ): EmergencyFlow {
    let keys = 0;
    return {
      patientId: 'patient-9',
      patientName: 'Ida Aching',
      officeId: 'office-two',
      timeZone: 'America/Chicago',
      now: () => new Date('2031-04-08T17:42:30Z'),
      signedInProviderId: null,
      ask: guard.ask,
      askText: guard.askText,
      wait: guard.menu.wait,
      loadTypes: async () => over.types ?? [toothache],
      loadProviders: async () => ({
        providers: over.providers ?? [hart, ito],
        dentists: [],
        default_provider_id: null,
        default_dentist_id: null,
      }),
      loadDayBook: async () => ({
        operatories: over.operatories ?? [chair('c1'), chair('c2')],
        appointments: [],
        blockouts: [],
      }),
      book: async (body) => {
        bodies.push(body);
        return { appointment_id: 'new-visit', event_id: 'event-5', warnings: [] };
      },
      newKey: () => `emergency-key-${(keys += 1)}`,
    };
  }

  it('emergency visit stops at the chair step with nothing posted', async () => {
    const guard = guardedMenu();
    const bodies: BookAppointmentRequest[] = [];
    const flow = emergencyFlow(guard, bodies);
    await assertStopsBeforeWrites(guard, () => runEmergencyVisit(flow), () => bodies, 'Chair');
  });

  it('emergency visit with one provider, one chair and two types still stops at the chair step with nothing posted', async () => {
    const guard = guardedMenu();
    const bodies: BookAppointmentRequest[] = [];
    const flow = emergencyFlow(guard, bodies, {
      types: [{ ...trauma, default_minutes: null }, toothache],
      providers: [hart],
      operatories: [chair('c1')],
    });
    await assertStopsBeforeWrites(guard, () => runEmergencyVisit(flow), () => bodies, 'Chair');
  });
});

describe('held keys stop before image writes', () => {
  const providers: OfficeProviderPayload[] = [
    { id: 'hyg-1', name: 'Rosa Quill', provider_role: 'hygienist' },
    { id: 'dds-1', name: 'Dr. Imani Cole', provider_role: 'dentist' },
  ];

  it('attach image stops at its confirm with nothing posted', async () => {
    const guard = guardedMenu({}, { 'Acquired on': '2026-11-12' });
    const posts: Array<{ command: CoreCommandPayload; notice: string }> = [];
    const flow: ImageFlow = {
      menu: guard.menu as ImageFlow['menu'],
      files: async () => ['chart-7/bitewing-left.png', 'chart-7/pano.jpg'],
      providers: async () => providers,
      entries: () => [],
      teeth: [],
      providerId: 'dds-1',
      today: () => '2026-11-12',
      post: async (command, notice) => {
        posts.push({ command, notice });
      },
      patientName: 'Marisol Vega',
    };
    await assertStopsBeforeWrites(guard, () => runAttachImage(flow), () => posts, 'File image');
  });
});

describe('held keys stop before ledger writes', () => {
  const refundable = ledgerRow({
    kind: 'payment',
    receipt_id: 'receipt-1',
    tender: 'card',
    amount_cents: 73_250,
    refundable_cents: 73_250,
    allowed_actions: ['refund'],
  });
  const applied = ledgerRow({
    kind: 'credit_applied',
    allocation_id: 'allocation-1',
    receipt_id: 'receipt-1',
    code: 'DEMO-RCT',
    tooth: '30',
    amount_cents: 73_250,
    allowed_actions: ['unapply'],
  });

  it('take payment stops at its summary with nothing posted', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const flow: PaymentFlow = {
      menu: guard.menu as PaymentFlow['menu'],
      take: async (body) => {
        posted.push(body);
        return { receipt_id: 'receipt-1', allocated_cents: body.amount_cents, credit_cents: 0, balance_after_cents: 0 };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runPayment(flow), () => posted, 'Take $0.10 by Card');
  });

  it('refund stops at its summary with nothing posted', async () => {
    const guard = guardedMenu();
    const sent: unknown[] = [];
    const flow = {
      menu: guard.menu as PaymentFlow['menu'],
      ledger: ledgerPayload([refundable]),
      refund: async (receiptId: string, body: unknown) => {
        sent.push([receiptId, body]);
        return { refund_id: 'refund-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runRefund(flow), () => sent, 'Refund $732.50 by Card');
  });

  it('un-apply stops at its summary with nothing posted', async () => {
    const guard = guardedMenu();
    const sent: unknown[] = [];
    const flow = {
      menu: guard.menu as PaymentFlow['menu'],
      ledger: ledgerPayload([refundable, applied]),
      unapply: async (allocationId: string, body: unknown) => {
        sent.push([allocationId, body]);
        return { entry_id: 'entry-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runUnapply(flow), () => sent, 'Un-apply $732.50 from DEMO-RCT 30');
  });

  it('reverse stops at its summary with nothing posted', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const payment = ledgerRow({
      entry_id: 'e-pay',
      receipt_id: 'receipt-9',
      occurred_on: '2026-11-09',
      kind: 'payment',
      tender: 'card',
      amount_cents: 40_000,
      entry_total_cents: 100_000,
      allowed_actions: ['reverse'],
    });
    const flow: ReverseFlow = {
      menu: guard.menu as ReverseFlow['menu'],
      row: payment,
      reverse: async (entryId, body) => {
        posted.push({ entryId, key: body.idempotency_key });
        return { entry_id: 'reversal-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runReverse(flow), () => posted, 'Reverse the Nov 9, 2026 payment of $1000.00');
  });

  it('set up payment plan stops at its summary with nothing posted', async () => {
    const guard = guardedMenu();
    const posted: unknown[] = [];
    const flow: SetUpPaymentPlanFlow = {
      menu: guard.menu as SetUpPaymentPlanFlow['menu'],
      ledger: ledgerPayload([]),
      today: TODAY,
      setUp: async (body) => {
        posted.push(body);
        return { payment_plan_id: 'plan-1' };
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(
      guard,
      () => runSetUpPaymentPlan(flow),
      () => posted,
      'Set up $0.10 plan: 1 × $0.10 monthly from Nov 11, 2026',
    );
  });
});

describe('held keys stop before note writes', () => {
  function noteFlow(guard: ReturnType<typeof guardedMenu>, notes: ChartNotePayload[], posts: CoreCommandPayload[]): NoteFlow {
    return {
      menu: guard.menu as NoteFlow['menu'],
      readNotes: async () => notes,
      post: async (command) => {
        posts.push(command);
      },
      appointmentId: 'visit-1',
      teeth: ['14', '15'],
      patientName: 'Marisol Reyes',
      providerName: 'Dr. Cole',
      today: TODAY,
      timeZone: 'UTC',
      canSign: true,
    };
  }

  it('write stops at its confirm with nothing posted', async () => {
    const guard = guardedMenu({}, { Subjective: 'Pain on 14' });
    const posts: CoreCommandPayload[] = [];
    const flow = noteFlow(guard, [], posts);
    await assertStopsBeforeWrites(guard, () => runWrite(flow), () => posts, 'Save note');
  });

  it('sign stops at its confirm with nothing posted', async () => {
    const guard = guardedMenu();
    const posts: CoreCommandPayload[] = [];
    const flow = noteFlow(guard, [chartNote()], posts);
    await assertStopsBeforeWrites(guard, () => runSign(flow), () => posts, 'Sign note');
  });

  it('correct stops at its confirm with nothing posted', async () => {
    const guard = guardedMenu();
    const posts: CoreCommandPayload[] = [];
    const signedNote = chartNote({
      allowed_actions: ['correct'],
      signed: { signer_name: 'Dr. Cole', signed_at: `${TODAY} 09:30:00` },
    });
    const flow = noteFlow(guard, [signedNote], posts);
    await assertStopsBeforeWrites(guard, () => runCorrect(flow), () => posts, 'Save correction');
  });
});

describe('held keys stop before person detail writes', () => {
  it('update details stops at its confirm with nothing saved', async () => {
    const guard = guardedMenu();
    const posts: unknown[] = [];
    const flow: UpdateFlow = {
      menu: guard.menu as UpdateFlow['menu'],
      patientName: 'Dmitri Kowalczyk',
      read: async () => ({ preferred_name: 'Dima', sex: 'male', language: 'ru', interpreter_needed: true }),
      save: async (body) => {
        posts.push(body);
      },
    };
    await assertStopsBeforeWrites(guard, () => runUpdateDetails(flow), () => posts, 'Update details');
  });

  it('provider of record stops at its confirm with nothing saved', async () => {
    const guard = guardedMenu();
    const posts: unknown[] = [];
    const flow: ProviderFlow = {
      menu: guard.menu as ProviderFlow['menu'],
      patientName: 'Marisol Vega',
      providers: async () => [{ id: 'dr-a', name: 'Dr. Naomi Abernathy', provider_role: 'dentist' }],
      save: async (providerId) => {
        posts.push(providerId);
      },
    };
    await assertStopsBeforeWrites(guard, () => runProviderOfRecord(flow), () => posts, 'Set provider of record');
  });
});

describe('held keys stop before predetermination writes', () => {
  it('record predetermination stops at its confirm with nothing recorded', async () => {
    const guard = guardedMenu({}, { 'Predetermination number': 'PD-1', 'Expires on': '2026-12-31' });
    const records: unknown[] = [];
    const items: OpenPlannedItemPayload[] = [
      {
        plan_item_id: 'i1',
        procedure_code_id: 'pc',
        label: 'Crown',
        phase: 1,
        material: null,
        alloy: null,
        target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
      },
    ];
    const flow: PredeterminationFlow = {
      menu: guard.menu as PredeterminationFlow['menu'],
      chartId: 'chart1',
      patientName: 'Marisol Vega',
      today: TODAY,
      coverages: async () => [
        {
          coverage_id: 'c1',
          ordinal: 'primary',
          carrier: 'Delta',
          plan: 'PPO',
          member_id: 'M1',
          group_number: null,
          effective_from: '2026-01-01',
          effective_to: null,
        },
      ],
      items: async () => items,
      record: async (body) => {
        records.push(body);
      },
      newKey: () => 'key-1',
    };
    await assertStopsBeforeWrites(guard, () => runPredetermination(flow), () => records, 'Record predetermination');
  });

  it('request predetermination stops at its confirm with nothing posted', async () => {
    const guard = guardedMenu({}, { [PROMPT_NARRATIVE]: 'Bridge narrative.' });
    const posted: unknown[] = [];
    const coverage: CoveragePayload = {
      coverage_id: 'cov-1',
      insurance_plan_id: 'plan-1',
      plan_name: 'PPO',
      carrier_name: 'Delta',
      subscriber_person_id: 'sub-1',
      subscriber_name: 'Marisol Vega',
      subscriber_relationship: 'self',
      member_id: 'MB-1042',
      group_number: 'GRP-88',
      ordinal: 'primary',
      effective_from: '2026-01-01',
      effective_to: null,
      verifications: [],
    };
    const registration: RegistrationPayload = {
      patient_id: 'pat-1',
      person_id: 'per-1',
      display_name: 'Marisol Vega',
      birth_date: '1986-04-12',
      mobile_phone: '5551234567',
      email: null,
      chart_number: 'C-1001',
      home_office_id: 'off-1',
      preferred_name: null,
      sex: null,
      language: null,
      interpreter_needed: false,
      provider_of_record: null,
      responsible_party: null,
      coverage: [coverage],
      recall_plan: { interval_months: 6, kind: 'prophy' },
    };
    const item: SummaryPlanItemPayload = {
      plan_item_id: 'i1',
      code: 'D6740',
      label: 'Retainer crown',
      phase: 1,
      fee_cents: 165_000,
      status: 'proposed',
      decision: null,
      estimate: null,
      estimate_basis: null,
      allowed_actions: ['accept', 'decline'],
      completed_on: null,
      target: '12',
    };
    const summary: ChartSummaryPayload = {
      identity: {
        birth_date: null,
        preferred_name: null,
        sex: null,
        language: null,
        interpreter_needed: false,
        provider_of_record: null,
        responsible_party: null,
      },
      visit: null,
      visit_withheld: false,
      coverage: [],
      money: null,
      recall: null,
      next_visit: null,
      next_visit_withheld: false,
      perio_exams: [],
      plan: {
        version_id: 'ver-1',
        items: [item],
        fee_cents: 165_000,
        phases: [{ phase: 1, fee_cents: 165_000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null }],
        max_note: null,
        unaccepted_cents: 165_000,
      },
      lab_cases: [],
      predeterminations: [],
      predetermination_requests: [],
      conditions: [],
    };
    const docs: DocumentPayload[] = [
      {
        id: 'd2',
        kind: 'radiograph',
        media_type: 'image/png',
        status: 'registered',
        teeth: ['12', '13', '14'],
        procedure_id: null,
        provider_name: 'Dr. Naomi Abernathy',
        acquired_on: '2026-11-10',
        registered_at: '2026-11-10T15:00:00Z',
      },
    ];
    const flow: PredeterminationRequestFlow = {
      menu: guard.menu as PredeterminationRequestFlow['menu'],
      chartId: 'chart-1',
      patientName: 'Marisol Vega',
      today: '2026-11-23',
      registration: async () => registration,
      summary: async () => summary,
      documents: async () => docs,
      submit: async (body) => {
        posted.push(body);
      },
      newKey: () => 'req-key-1',
    };
    await assertStopsBeforeWrites(guard, () => runRequestPredetermination(flow), () => posted, PROMPT_PREDET_REQ_CONFIRM);
  });
});

describe('held keys stop before rebook writes', () => {
  it('rebook stops at the opening step with nothing posted', async () => {
    const guard = guardedMenu();
    const bodies: RebookAppointmentRequest[] = [];
    const restorative: BookingAppointmentTypePayload = {
      id: 'restorative-type',
      name: 'Restorative',
      color: '#e6f4f1',
      provider_role: 'hygienist',
      default_minutes: 60,
      exam_minutes: null,
      operatory_ids: [],
    };
    const slot: BookingSlotPayload = {
      starts_local: '2031-04-08T10:20:00',
      provider_id: 'rowan',
      operatory_id: 'chair-b',
      exam_dentist_id: null,
      in_matching_zone: false,
    };
    const flow: RebookFlow = {
      visit: {
        appointmentId: 'old-visit',
        patientId: 'patient-9',
        patientName: 'Ida Rebooked',
        appointmentTypeId: restorative.id,
        minutes: 45,
      },
      officeId: 'office-two',
      date: '2031-04-07',
      chairs: { 'chair-a': 'Chair A', 'chair-b': 'Chair B' },
      wait: guard.menu.wait,
      ask: guard.ask,
      askText: guard.askText,
      askDate: guard.askDate,
      askTime: guard.askTime,
      loadTypes: async () => [restorative],
      loadProviders: async () => ({
        providers: [{ id: 'quinn', name: 'Quinn Alder, RDH' }, { id: 'rowan', name: 'Rowan Pike, RDH' }],
        dentists: [{ id: 'tess', name: 'Dr. Tess Imura' }],
        default_provider_id: 'quinn',
        default_dentist_id: 'tess',
      }),
      loadOpenings: async () => ({ slots: [slot], truncated: false }),
      rebook: async (body) => {
        bodies.push(body);
        return { appointment_id: 'new-visit', event_id: 'event-77', warnings: [] };
      },
      newKey: () => 'rebook-key-1',
    };
    await assertStopsBeforeWrites(guard, () => runRebook(flow), () => bodies, 'Opening');
  });
});

describe('held keys stop before recall plan writes', () => {
  function recallFlow(guard: ReturnType<typeof guardedMenu>, posts: unknown[]): RecallPlanFlow {
    return {
      menu: guard.menu as RecallPlanFlow['menu'],
      patientName: 'Perrin Kessler',
      read: async () => ({ interval_months: null, kind: 'prophy', from: null }),
      save: async (body) => {
        posts.push(body);
      },
    };
  }

  it('stops at the confirm step on the preset path with nothing saved', async () => {
    const guard = guardedMenu();
    const posts: unknown[] = [];
    const flow = recallFlow(guard, posts);
    await assertStopsBeforeWrites(guard, () => runRecallPlan(flow), () => posts, PROMPT_SET_RECALL_PLAN);
  });

  it('stops at the confirm step on the typed-months path with nothing saved', async () => {
    const guard = guardedMenu({ [PROMPT_RECALL_INTERVAL]: 'other' }, { [PROMPT_RECALL_MONTHS]: '4' });
    const posts: unknown[] = [];
    const flow = recallFlow(guard, posts);
    await assertStopsBeforeWrites(guard, () => runRecallPlan(flow), () => posts, PROMPT_SET_RECALL_PLAN);
  });
});

describe('held keys stop before register writes', () => {
  function registerFlow(guard: ReturnType<typeof guardedMenu>, registered: RegisterPatientRequest[], created: unknown[]): RegisterFlow {
    let keys = 0;
    return {
      officeId: 'office-1',
      today: TODAY,
      menu: guard.menu as RegisterFlow['menu'],
      findPersons: async () => [],
      createPerson: async (body) => {
        created.push(body);
        return { person_id: 'person-new' };
      },
      register: async (body) => {
        registered.push(body);
        return { patient_id: 'patient-new', person_id: 'p', chart_id: 'c' };
      },
      referralSources: async () => [],
      newKey: () => `key-${(keys += 1)}`,
    };
  }

  it('register stops at the confirm sentence with nothing posted', async () => {
    const guard = guardedMenu();
    const registered: RegisterPatientRequest[] = [];
    const created: unknown[] = [];
    const flow = registerFlow(guard, registered, created);
    await assertStopsBeforeWrites(guard, () => runRegister(flow), () => [...registered, ...created], 'Confirm');
  });

  it('register with a new responsible person stops at that persons mobile before the person is created', async () => {
    const guard = guardedMenu({ 'Responsible party': 'new' });
    const registered: RegisterPatientRequest[] = [];
    const created: unknown[] = [];
    const flow = registerFlow(guard, registered, created);
    await assertStopsBeforeWrites(guard, () => runRegister(flow), () => [...registered, ...created], 'New person mobile');
  });
});
