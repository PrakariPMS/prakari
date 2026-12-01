import type {
  CreateDhmoPlanRequest,
  FeeScheduleSummaryPayload,
  FeeSetPayload,
  InsurancePlanPayload,
  NetworkPlanPayload,
  NetworkProviderPayload,
  OfficePayload,
  ProcedureCodeSummaryPayload,
  ProviderPlanNetworksPayload,
  ProviderPlanNetworkStatusPayload,
  SetFeeRequest,
  SetProviderPlanNetworkRequest,
} from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import { shortDate } from '../time.ts';
import type { MenuSurface } from './controller.ts';
import { MenuCancel } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class FeesStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'FeesStopped';
  }
}

export const NO_FEE_SCHEDULES = 'No fee schedules are set up.';
export const NO_PROCEDURE_CODES = 'No procedure codes are set up.';

const NUMBERED = 9;
const PROMPT_SCHEDULE = 'Fee schedule';
const PROMPT_CODE = 'Procedure code';
const PROMPT_EFFECTIVE = 'Effective from';
const PROMPT_AMOUNT = 'Fee amount';
const SAVE = 'save';

export type FeeFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  load: () => Promise<{
    today: string;
    schedules: readonly FeeScheduleSummaryPayload[];
    codes: readonly ProcedureCodeSummaryPayload[];
  }>;
  save: (feeScheduleId: string, body: SetFeeRequest) => Promise<FeeSetPayload>;
  newKey: () => string;
};

export function feeOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new FeesStopped('The current office is not available; choose an office on the day book.');
  }
  return office;
}

function scheduleOption(schedule: FeeScheduleSummaryPayload, index: number): SelectOption {
  const option: SelectOption = { id: schedule.id, label: schedule.name, glyph: 'rows' };
  if (index < NUMBERED) option.key = String(index + 1);
  return option;
}

function codeOption(code: ProcedureCodeSummaryPayload, index: number): SelectOption {
  const option: SelectOption = { id: code.id, label: `${code.code} · ${code.label}`, glyph: 'rows' };
  if (index < NUMBERED) option.key = String(index + 1);
  return option;
}

export function feeConfirmPrompt(
  scheduleName: string,
  codeText: string,
  amountCents: number,
  effectiveFrom: string,
): string {
  return `Set ${codeText} on ${scheduleName} to ${formatCents(amountCents)} effective ${shortDate(effectiveFrom)}?`;
}

export function feeToast(
  scheduleName: string,
  codeText: string,
  amountCents: number,
  effectiveFrom: string,
): string {
  return `Set ${codeText} on ${scheduleName} to ${formatCents(amountCents)} effective ${shortDate(effectiveFrom)}`;
}

export async function runSetFee(flow: FeeFlow): Promise<string> {
  await Promise.resolve();
  const loaded = await flow.menu.wait(flow.load());
  if (loaded.schedules.length === 0) throw new FeesStopped(NO_FEE_SCHEDULES);
  if (loaded.codes.length === 0) throw new FeesStopped(NO_PROCEDURE_CODES);
  const scheduleId = await flow.menu.select(loaded.schedules.map(scheduleOption), { prompt: PROMPT_SCHEDULE });
  if (typeof scheduleId !== 'string') throw new MenuCancel();
  const schedule = loaded.schedules.find((row) => row.id === scheduleId);
  if (schedule === undefined) throw new MenuCancel();
  const codeId = await flow.menu.select(loaded.codes.map(codeOption), { prompt: PROMPT_CODE });
  if (typeof codeId !== 'string') throw new MenuCancel();
  const code = loaded.codes.find((row) => row.id === codeId);
  if (code === undefined) throw new MenuCancel();
  const typedDate = await flow.menu.typed(PROMPT_EFFECTIVE, {
    kind: 'date',
    today: loaded.today,
    optional: true,
    blankHint: `Press Enter for ${shortDate(loaded.today)}.`,
  });
  const effectiveFrom = typedDate === null || typedDate === '' ? loaded.today : typedDate;
  const amountCents = Number(await flow.menu.typed(PROMPT_AMOUNT, { kind: 'money' }));
  await confirmWith(
    flow,
    { id: SAVE, label: `Set ${code.code} to ${formatCents(amountCents)}`, glyph: 'check' },
    feeConfirmPrompt(schedule.name, code.code, amountCents, effectiveFrom),
  );
  await flow.save(schedule.id, {
    idempotency_key: flow.newKey(),
    procedure_code_id: code.id,
    effective_from: effectiveFrom,
    amount_cents: amountCents,
  });
  return feeToast(schedule.name, code.code, amountCents, effectiveFrom);
}

export const NO_NETWORK_PROVIDERS = 'No providers are set up.';
export const NO_NETWORK_PLANS = 'No insurance plans are set up.';
const PROMPT_NETWORK_PROVIDER = 'Provider';
const PROMPT_NETWORK_PLAN = 'Insurance plan';
const IN_NETWORK_CHOICE = 'in';
const OUT_OF_NETWORK_CHOICE = 'out';
const NO_CONTRACTED_SCHEDULE_REASON = 'This plan has no contracted fee schedule.';

export type ProviderNetworkFlow = {
  menu: Pick<MenuSurface, 'input' | 'select' | 'typed' | 'wait'>;
  load: () => Promise<ProviderPlanNetworksPayload>;
  save: (body: SetProviderPlanNetworkRequest) => Promise<ProviderPlanNetworkStatusPayload>;
  newKey: () => string;
};

function networkProviderOption(provider: NetworkProviderPayload, index: number): SelectOption {
  const option: SelectOption = { id: provider.id, label: provider.name, glyph: 'user' };
  if (provider.role !== null && provider.role !== '') option.description = provider.role;
  if (index < NUMBERED) option.key = String(index + 1);
  return option;
}

function planStatusText(plan: NetworkPlanPayload, inNetwork: boolean): string {
  if (inNetwork) return 'In network';
  if (!plan.has_allowed_schedule) return 'Out of network · no contracted schedule';
  return 'Out of network';
}

function networkPlanOption(
  plan: NetworkPlanPayload,
  inNetwork: boolean,
  index: number,
): SelectOption {
  const option: SelectOption = {
    id: plan.insurance_plan_id,
    label: `${plan.carrier_name} · ${plan.plan_name}`,
    description: planStatusText(plan, inNetwork),
    glyph: 'rows',
  };
  if (index < NUMBERED) option.key = String(index + 1);
  return option;
}

function planFullName(plan: Pick<NetworkPlanPayload, 'carrier_name' | 'plan_name'>): string {
  return plan.plan_name.startsWith(plan.carrier_name)
    ? plan.plan_name
    : `${plan.carrier_name} ${plan.plan_name}`;
}

export function networkConfirmPrompt(
  providerName: string,
  planName: string,
  inNetwork: boolean,
): string {
  const status = inNetwork ? 'in network' : 'out of network';
  return `Set ${providerName} as ${status} for ${planName}?`;
}

export function networkToast(
  providerName: string,
  planName: string,
  inNetwork: boolean,
): string {
  const status = inNetwork ? 'in network' : 'out of network';
  return `${providerName} is now ${status} for ${planName}`;
}

export async function runSetProviderNetwork(flow: ProviderNetworkFlow): Promise<string> {
  await Promise.resolve();
  const loaded = await flow.menu.wait(flow.load());
  if (loaded.providers.length === 0) throw new FeesStopped(NO_NETWORK_PROVIDERS);
  if (loaded.plans.length === 0) throw new FeesStopped(NO_NETWORK_PLANS);
  const providerId = await flow.menu.select(loaded.providers.map(networkProviderOption), {
    prompt: PROMPT_NETWORK_PROVIDER,
  });
  if (typeof providerId !== 'string') throw new MenuCancel();
  const provider = loaded.providers.find((row) => row.id === providerId);
  if (provider === undefined) throw new MenuCancel();
  const statusFor = (planId: string): boolean =>
    loaded.statuses.find(
      (entry) => entry.provider_id === provider.id && entry.insurance_plan_id === planId,
    )?.in_network ?? false;
  const planId = await flow.menu.select(
    loaded.plans.map((plan, index) => networkPlanOption(plan, statusFor(plan.insurance_plan_id), index)),
    { prompt: PROMPT_NETWORK_PLAN },
  );
  if (typeof planId !== 'string') throw new MenuCancel();
  const plan = loaded.plans.find((row) => row.insurance_plan_id === planId);
  if (plan === undefined) throw new MenuCancel();
  const currentlyInNetwork = statusFor(plan.insurance_plan_id);
  const fullName = planFullName(plan);
  const statusOptions: SelectOption[] = [
    {
      id: IN_NETWORK_CHOICE,
      label: 'In network',
      key: 'i',
      glyph: 'check',
      ...(plan.has_allowed_schedule ? {} : { disabled: NO_CONTRACTED_SCHEDULE_REASON }),
    },
    {
      id: OUT_OF_NETWORK_CHOICE,
      label: 'Out of network',
      key: 'o',
      glyph: 'rows',
    },
  ];
  const initialChoice = currentlyInNetwork
    ? OUT_OF_NETWORK_CHOICE
    : plan.has_allowed_schedule
      ? IN_NETWORK_CHOICE
      : OUT_OF_NETWORK_CHOICE;
  const choice = await flow.menu.select(statusOptions, {
    prompt: `${provider.name} · ${fullName}`,
    initial: initialChoice,
  });
  if (typeof choice !== 'string') throw new MenuCancel();
  const inNetwork = choice === IN_NETWORK_CHOICE;
  const statusLabel = inNetwork ? 'in network' : 'out of network';
  await confirmWith(
    flow,
    { id: SAVE, label: `Set ${statusLabel}`, glyph: 'check' },
    networkConfirmPrompt(provider.name, fullName, inNetwork),
  );
  await flow.save({
    idempotency_key: flow.newKey(),
    provider_id: provider.id,
    insurance_plan_id: plan.insurance_plan_id,
    in_network: inNetwork,
  });
  return networkToast(provider.name, fullName, inNetwork);
}

const PROMPT_DHMO_CARRIER = 'DHMO carrier name';
const PROMPT_DHMO_NAME = 'DHMO plan name';
const PROMPT_DHMO_CAPITATION = 'Monthly capitation per member';
const PROMPT_DHMO_SCHEDULE = 'DHMO copay fee schedule';
export const DHMO_CARRIER_REQUIRED = 'Enter the insurance carrier name.';
export const DHMO_PLAN_NAME_REQUIRED = 'Enter the DHMO plan name.';

export type DhmoPlanFlow = {
  menu: Pick<MenuSurface, 'input' | 'select' | 'typed' | 'wait'>;
  load: () => Promise<readonly FeeScheduleSummaryPayload[]>;
  save: (body: CreateDhmoPlanRequest) => Promise<InsurancePlanPayload>;
  newKey: () => string;
};

export function dhmoPlanConfirmPrompt(
  carrierName: string,
  planName: string,
  capitationCents: number,
  scheduleName: string,
): string {
  return `Create DHMO plan ${carrierName} · ${planName} (${formatCents(capitationCents)}/mo, ${scheduleName})?`;
}

export function dhmoPlanToast(
  carrierName: string,
  planName: string,
  capitationCents: number,
): string {
  return `Created DHMO plan ${carrierName} · ${planName} (${formatCents(capitationCents)}/mo)`;
}

export async function runCreateDhmoPlan(flow: DhmoPlanFlow): Promise<string> {
  await Promise.resolve();
  const schedules = await flow.menu.wait(flow.load());
  if (schedules.length === 0) throw new FeesStopped(NO_FEE_SCHEDULES);
  const carrierName = (await flow.menu.input(PROMPT_DHMO_CARRIER)).trim();
  if (carrierName === '') throw new FeesStopped(DHMO_CARRIER_REQUIRED);
  const planName = (await flow.menu.input(PROMPT_DHMO_NAME)).trim();
  if (planName === '') throw new FeesStopped(DHMO_PLAN_NAME_REQUIRED);
  const capitationCents = Number(await flow.menu.typed(PROMPT_DHMO_CAPITATION, { kind: 'money' }));
  const scheduleId = await flow.menu.select(schedules.map(scheduleOption), { prompt: PROMPT_DHMO_SCHEDULE });
  if (typeof scheduleId !== 'string') throw new MenuCancel();
  const schedule = schedules.find((row) => row.id === scheduleId);
  if (schedule === undefined) throw new MenuCancel();
  await confirmWith(
    flow,
    { id: SAVE, label: `Create ${carrierName} · ${planName}`, glyph: 'check' },
    dhmoPlanConfirmPrompt(carrierName, planName, capitationCents, schedule.name),
  );
  const saved = await flow.save({
    idempotency_key: flow.newKey(),
    carrier_name: carrierName,
    name: planName,
    monthly_capitation_cents: capitationCents,
    fee_schedule_id: schedule.id,
  });
  return dhmoPlanToast(saved.carrier_name, saved.name, capitationCents);
}
