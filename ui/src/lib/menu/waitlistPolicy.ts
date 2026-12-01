import type {
  AddWaitlistEntryRequest,
  AppointmentDepositPayload,
  CollectDepositRequest,
  LateCancelFeePayload,
  OfficeProviderPayload,
  PeopleMatchPayload,
  PracticePoliciesPayload,
  SetPracticePoliciesRequest,
  WaitlistEntryAddedPayload,
  WaitlistPriorityPayload,
  WaiveLateCancelFeeRequest,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import { formatCents, tenderLabel, tenderOptions } from './ledger.ts';
import type { CurrentPatient, SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class WaitlistPolicyStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'WaitlistPolicyStopped';
  }
}

export const NO_PENDING_DEPOSIT = 'This visit does not have a pending deposit.';

const NUMBERED = 9;
const SAVE = 'save';
const ANY_PROVIDER = 'any';
const CURRENT_PATIENT = 'current';
const FIND_PATIENT = 'find';
const FINANCING_TENDER = 'financing';

export type PracticePoliciesFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  load: () => Promise<PracticePoliciesPayload>;
  save: (body: SetPracticePoliciesRequest) => Promise<PracticePoliciesPayload>;
  newKey: () => string;
};

export type AddWaitlistFlow = {
  officeId: string;
  current: CurrentPatient | null;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  providers: () => Promise<readonly OfficeProviderPayload[]>;
  findPeople: (query: string, limit: number) => Promise<readonly PeopleMatchPayload[]>;
  add: (body: AddWaitlistEntryRequest) => Promise<WaitlistEntryAddedPayload>;
  newKey: () => string;
};

export type CollectDepositFlow = {
  appointmentId: string;
  patientName: string;
  requiredCents: number;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  collect: (appointmentId: string, body: CollectDepositRequest) => Promise<AppointmentDepositPayload>;
  newKey: () => string;
};

export type WaiveFeeFlow = {
  feeId: string;
  code: string;
  amountCents: number;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  waive: (feeId: string, body: WaiveLateCancelFeeRequest) => Promise<LateCancelFeePayload>;
  newKey: () => string;
};

function parseWholeNumber(raw: string, fallback: number, min: number, label: string): number {
  const trimmed = raw.trim();
  if (trimmed === '') return fallback;
  if (!/^\d+$/.test(trimmed)) {
    throw new WaitlistPolicyStopped(`Enter a whole number for ${label}.`);
  }
  const value = Number.parseInt(trimmed, 10);
  if (!Number.isFinite(value) || value < min) {
    throw new WaitlistPolicyStopped(`Enter at least ${min} for ${label}.`);
  }
  return value;
}

function parseDollarCents(raw: string, fallback: number, label: string): number {
  const trimmed = raw.trim().replace(/^\$/, '');
  if (trimmed === '') return fallback;
  if (!/^\d+(\.\d{1,2})?$/.test(trimmed)) {
    throw new WaitlistPolicyStopped(`Enter a dollar amount for ${label}.`);
  }
  const [dollarsText, centsText = ''] = trimmed.split('.');
  const dollars = Number.parseInt(dollarsText, 10);
  const cents = Number.parseInt(centsText.padEnd(2, '0'), 10);
  return dollars * 100 + cents;
}

export async function runSetPracticePolicies(flow: PracticePoliciesFlow): Promise<string> {
  await Promise.resolve();
  const current = await flow.menu.wait(flow.load());
  const hoursInput = await flow.menu.input(
    `Late cancellation hours (Enter for ${current.late_cancel_hours})`,
  );
  const lateCancelHours = parseWholeNumber(
    hoursInput,
    current.late_cancel_hours,
    0,
    'late cancellation hours',
  );
  const feeInput = await flow.menu.input(
    `Late cancellation fee in USD (Enter for ${formatCents(current.late_cancel_fee_cents)})`,
  );
  const lateCancelFeeCents = parseDollarCents(
    feeInput,
    current.late_cancel_fee_cents,
    'late cancellation fee',
  );
  const codeInput = await flow.menu.input(
    `Late cancellation code (Enter for ${current.late_cancel_fee_code})`,
  );
  const lateCancelFeeCode = codeInput.trim() === '' ? current.late_cancel_fee_code : codeInput.trim();
  const thresholdInput = await flow.menu.input(
    `Long appointment threshold in minutes (Enter for ${current.long_visit_threshold_minutes})`,
  );
  const longVisitThresholdMinutes = parseWholeNumber(
    thresholdInput,
    current.long_visit_threshold_minutes,
    1,
    'long appointment threshold',
  );
  const depositInput = await flow.menu.input(
    `Long appointment deposit in USD (Enter for ${formatCents(current.long_visit_deposit_cents)})`,
  );
  const longVisitDepositCents = parseDollarCents(
    depositInput,
    current.long_visit_deposit_cents,
    'long appointment deposit',
  );
  const perioOptions: SelectOption[] = current.forbid_delete_finalized_perio
    ? [
        { id: 'forbid', label: 'Forbid deleting finalized perio exams', key: 'f', glyph: 'check' },
        { id: 'allow', label: 'Allow entering finalized exams in error', key: 'a', glyph: 'rows' },
      ]
    : [
        { id: 'allow', label: 'Allow entering finalized exams in error', key: 'a', glyph: 'rows' },
        { id: 'forbid', label: 'Forbid deleting finalized perio exams', key: 'f', glyph: 'check' },
      ];
  const perioChoice = await flow.menu.select(perioOptions, {
    prompt: 'Forbid deleting finalized perio exams',
  });
  if (perioChoice !== 'allow' && perioChoice !== 'forbid') throw new MenuCancel();
  const forbidDeleteFinalizedPerio = perioChoice === 'forbid';
  const perioSummary = forbidDeleteFinalizedPerio
    ? 'finalized perio delete forbidden'
    : 'finalized perio delete allowed';
  const summary = `Late cancel ${formatCents(lateCancelFeeCents)} within ${lateCancelHours}h (${lateCancelFeeCode}); deposit ${formatCents(longVisitDepositCents)} over ${longVisitThresholdMinutes} min; ${perioSummary}`;
  await confirmWith(
    flow,
    { id: SAVE, label: 'Save scheduling policies', glyph: 'check' },
    `Save policies? ${summary}`,
  );
  await flow.save({
    idempotency_key: flow.newKey(),
    late_cancel_hours: lateCancelHours,
    late_cancel_fee_cents: lateCancelFeeCents,
    late_cancel_fee_code: lateCancelFeeCode,
    long_visit_threshold_minutes: longVisitThresholdMinutes,
    long_visit_deposit_cents: longVisitDepositCents,
    forbid_delete_finalized_perio: forbidDeleteFinalizedPerio,
  });
  return `Saved policies: ${summary}`;
}

export async function runAddWaitlistEntry(
  flow: AddWaitlistFlow,
): Promise<{ entryId: string; patientName: string }> {
  await Promise.resolve();
  const providers = await flow.menu.wait(flow.providers());
  let patientId: string;
  let patientName: string;
  if (flow.current !== null) {
    const currentLabel = flow.current.name ?? flow.current.chartNumber ?? 'Current patient';
    const choice = await flow.menu.select(
      [
        { id: CURRENT_PATIENT, label: currentLabel, key: '1', glyph: 'user' },
        { id: FIND_PATIENT, label: 'Find another patient', key: 'f', glyph: 'search' },
      ],
      { prompt: 'Waitlist patient' },
    );
    if (choice === CURRENT_PATIENT) {
      patientId = flow.current.patientId;
      patientName = currentLabel;
    } else if (choice === FIND_PATIENT) {
      const picked = await pickPatient(flow);
      patientId = picked.patient_id;
      patientName = picked.display_name;
    } else {
      throw new MenuCancel();
    }
  } else {
    const picked = await pickPatient(flow);
    patientId = picked.patient_id;
    patientName = picked.display_name;
  }

  const providerOptions: SelectOption[] = [
    { id: ANY_PROVIDER, label: 'Any provider', key: 'a', glyph: 'user' },
    ...providers.map((provider, index): SelectOption => {
      const option: SelectOption = { id: provider.id, label: provider.name, glyph: 'user' };
      if (index < NUMBERED) option.key = String(index + 1);
      return option;
    }),
  ];
  const providerChoice = await flow.menu.select(providerOptions, { prompt: 'Preferred provider' });
  if (typeof providerChoice !== 'string') throw new MenuCancel();
  const providerId = providerChoice === ANY_PROVIDER ? null : providerChoice;
  const providerLabel =
    providerId === null
      ? 'any provider'
      : providers.find((row) => row.id === providerId)?.name ?? 'provider';

  const minutesInput = await flow.menu.input('Needed minutes (Enter for 60)');
  const neededMinutes = parseWholeNumber(minutesInput, 60, 1, 'needed minutes');

  const priorityChoice = await flow.menu.select(
    [
      { id: 'normal', label: 'Normal', key: 'n', glyph: 'clock' },
      { id: 'urgent', label: 'Urgent', key: 'u', glyph: 'check' },
    ],
    { prompt: 'Priority' },
  );
  if (priorityChoice !== 'normal' && priorityChoice !== 'urgent') throw new MenuCancel();
  const priority: WaitlistPriorityPayload = priorityChoice;

  const notesInput = await flow.menu.input('Notes (optional, Enter to skip)');
  const notes = notesInput.trim() === '' ? null : notesInput.trim();

  await confirmWith(
    flow,
    { id: SAVE, label: `Add ${patientName} to waitlist`, glyph: 'check' },
    `Add ${patientName} (${neededMinutes} min with ${providerLabel}, ${priority}) to waitlist?`,
  );
  const added = await flow.add({
    idempotency_key: flow.newKey(),
    office_id: flow.officeId,
    patient_id: patientId,
    provider_id: providerId,
    appointment_type_id: null,
    needed_minutes: neededMinutes,
    priority,
    notes,
  });
  return { entryId: added.entry_id, patientName };
}

async function pickPatient(flow: AddWaitlistFlow): Promise<PeopleMatchPayload> {
  const query = (await flow.menu.input('Find patient for waitlist')).trim();
  if (query === '') {
    throw new WaitlistPolicyStopped('Enter a patient name to search.');
  }
  const matches = await flow.menu.wait(flow.findPeople(query, 8));
  if (matches.length === 0) {
    throw new WaitlistPolicyStopped(`No patient matched "${query}".`);
  }
  const options = matches.map((person, index): SelectOption => {
    const option: SelectOption = { id: person.patient_id, label: person.display_name, glyph: 'user' };
    if (index < NUMBERED) option.key = String(index + 1);
    return option;
  });
  const picked = await flow.menu.select(options, { prompt: 'Select patient' });
  if (typeof picked !== 'string') throw new MenuCancel();
  const match = matches.find((row) => row.patient_id === picked);
  if (match === undefined) throw new MenuCancel();
  return match;
}

export async function runCollectDeposit(flow: CollectDepositFlow): Promise<AppointmentDepositPayload> {
  await Promise.resolve();
  const tender = await flow.menu.select(tenderOptions(), { prompt: 'Deposit tender' });
  if (typeof tender !== 'string') throw new MenuCancel();
  let source: string | null = null;
  if (tender === FINANCING_TENDER) {
    const financing = (await flow.menu.input('Financing company')).trim();
    if (financing === '') throw new WaitlistPolicyStopped('Enter a financing company.');
    source = financing;
  }
  const amountInput = await flow.menu.input(
    `Deposit amount in USD (Enter for ${formatCents(flow.requiredCents)})`,
  );
  const amountCents = parseDollarCents(amountInput, flow.requiredCents, 'deposit amount');
  await confirmWith(
    flow,
    { id: SAVE, label: `Collect ${formatCents(amountCents)} deposit`, glyph: 'check' },
    `Collect ${formatCents(amountCents)} (${tenderLabel(tender)}) deposit for ${flow.patientName} to hold visit?`,
  );
  return flow.collect(flow.appointmentId, {
    idempotency_key: flow.newKey(),
    amount_cents: amountCents,
    method: tender,
    source,
  });
}

export async function runWaiveLateCancelFee(flow: WaiveFeeFlow): Promise<LateCancelFeePayload> {
  await Promise.resolve();
  const reason = (await flow.menu.input('Reason for waiving late cancellation fee')).trim();
  if (reason === '') {
    throw new WaitlistPolicyStopped('Enter a reason for waiving the late cancellation fee.');
  }
  await confirmWith(
    flow,
    { id: SAVE, label: `Waive ${formatCents(flow.amountCents)} fee`, glyph: 'check' },
    `Waive ${flow.code} late cancellation fee of ${formatCents(flow.amountCents)} (${reason})?`,
  );
  return flow.waive(flow.feeId, {
    idempotency_key: flow.newKey(),
    reason,
  });
}
