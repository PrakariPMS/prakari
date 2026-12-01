import type {
  AcceptWebIntakeRequestBody,
  AcceptedWebIntakeRequestPayload,
  BookingAppointmentTypePayload,
  OnlineBookingRulePayload,
  OnlineBookingSlotPayload,
  SetOnlineBookingRuleRequest,
  WebIntakeRequestPayload,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class OnlineIntakeStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'OnlineIntakeStopped';
  }
}

const NUMBERED = 9;
const SAVE = 'save';
const TIME_PATTERN = /^([01]\d|2[0-3]):[0-5]\d$/;

export type OnlineBookingRuleFlow = {
  officeId: string;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  appointmentTypes: () => Promise<readonly BookingAppointmentTypePayload[]>;
  rules: () => Promise<readonly OnlineBookingRulePayload[]>;
  save: (body: SetOnlineBookingRuleRequest) => Promise<OnlineBookingRulePayload>;
  newKey: () => string;
};

export type AcceptIntakeFlow = {
  request: WebIntakeRequestPayload;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  openings: () => Promise<readonly OnlineBookingSlotPayload[]>;
  accept: (
    requestId: string,
    body: AcceptWebIntakeRequestBody,
  ) => Promise<AcceptedWebIntakeRequestPayload>;
  newKey: () => string;
};

function parseHhmm(raw: string, fallback: string, label: string): string {
  const trimmed = raw.trim();
  const value = trimmed === '' ? fallback : trimmed;
  if (!TIME_PATTERN.test(value)) {
    throw new OnlineIntakeStopped(`Enter HH:MM (24-hour) for ${label}.`);
  }
  return value;
}

export async function runSetOnlineBookingRule(flow: OnlineBookingRuleFlow): Promise<string> {
  await Promise.resolve();
  const [types, existingRules] = await flow.menu.wait(
    Promise.all([flow.appointmentTypes(), flow.rules()]),
  );
  if (types.length === 0) {
    throw new OnlineIntakeStopped('No appointment types are configured for this office.');
  }
  const byType = new Map(existingRules.map((rule) => [rule.appointment_type_id, rule]));
  const typeOptions = types.map((kind, index): SelectOption => {
    const existing = byType.get(kind.id);
    const detail = existing === undefined
      ? 'not released'
      : existing.enabled
        ? `released ${existing.earliest_time}\u2013${existing.latest_time}`
        : 'disabled';
    const option: SelectOption = {
      id: kind.id,
      label: `${kind.name} · ${detail}`,
      glyph: 'calendar',
    };
    if (index < NUMBERED) option.key = String(index + 1);
    return option;
  });
  const pickedTypeId = await flow.menu.select(typeOptions, {
    prompt: 'Online booking appointment type',
  });
  if (typeof pickedTypeId !== 'string') throw new MenuCancel();
  const chosenType = types.find((kind) => kind.id === pickedTypeId);
  if (chosenType === undefined) throw new MenuCancel();
  const current = byType.get(chosenType.id);

  const releaseChoice = await flow.menu.select(
    [
      { id: 'yes', label: 'Release for online booking', key: 'y', glyph: 'check' },
      { id: 'no', label: 'Do not release', key: 'n', glyph: 'x' },
    ],
    { prompt: `Release ${chosenType.name} online?` },
  );
  if (releaseChoice !== 'yes' && releaseChoice !== 'no') throw new MenuCancel();
  const enabled = releaseChoice === 'yes';

  const defaultEarliest = current?.earliest_time ?? '08:00';
  const defaultLatest = current?.latest_time ?? '16:00';
  const earliestRaw = await flow.menu.input(
    `Earliest online time HH:MM (Enter for ${defaultEarliest})`,
  );
  const earliestTime = parseHhmm(earliestRaw, defaultEarliest, 'earliest online time');
  const latestRaw = await flow.menu.input(`Latest online time HH:MM (Enter for ${defaultLatest})`);
  const latestTime = parseHhmm(latestRaw, defaultLatest, 'latest online time');
  if (earliestTime >= latestTime) {
    throw new OnlineIntakeStopped('Earliest online time must be before latest online time.');
  }

  const networkChoice = await flow.menu.select(
    [
      { id: 'in_network', label: 'Require in-network provider', key: 'i', glyph: 'check' },
      { id: 'any', label: 'Allow any provider', key: 'a', glyph: 'user' },
    ],
    { prompt: 'Insurance network rule' },
  );
  if (networkChoice !== 'in_network' && networkChoice !== 'any') throw new MenuCancel();
  const requireInNetwork = networkChoice === 'in_network';

  const formsChoice = await flow.menu.select(
    [
      { id: 'required', label: 'Require pre-arrival forms', key: 'r', glyph: 'check' },
      { id: 'optional', label: 'Allow without pre-arrival forms', key: 'o', glyph: 'rows' },
    ],
    { prompt: 'Pre-arrival forms rule' },
  );
  if (formsChoice !== 'required' && formsChoice !== 'optional') throw new MenuCancel();
  const requirePreArrivalForms = formsChoice === 'required';

  const summary = enabled
    ? `${chosenType.name} online ${earliestTime}\u2013${latestTime}${requireInNetwork ? ', in-network only' : ''}${requirePreArrivalForms ? ', forms required' : ''}`
    : `${chosenType.name} not released online`;
  await confirmWith(
    flow,
    { id: SAVE, label: 'Save online booking rule', glyph: 'check' },
    `Save rule? ${summary}`,
  );
  await flow.save({
    idempotency_key: flow.newKey(),
    office_id: flow.officeId,
    appointment_type_id: chosenType.id,
    enabled,
    earliest_time: earliestTime,
    latest_time: latestTime,
    require_in_network: requireInNetwork,
    require_pre_arrival_forms: requirePreArrivalForms,
  });
  return `Saved online booking rule: ${summary}`;
}

export async function runAcceptWebIntakeRequest(
  flow: AcceptIntakeFlow,
): Promise<{ accepted: AcceptedWebIntakeRequestPayload; slot: OnlineBookingSlotPayload }> {
  await Promise.resolve();
  const slots = await flow.menu.wait(flow.openings());
  if (slots.length === 0) {
    throw new OnlineIntakeStopped('No openings match this request in the next 14 days.');
  }
  const fullName = `${flow.request.first_name} ${flow.request.last_name}`;
  const slotOptions = slots.map((slot, index): SelectOption => {
    const label = `${slot.starts_local.slice(0, 16).replace('T', ' ')} · ${slot.provider_name} · ${slot.operatory_name}`;
    const option: SelectOption = {
      id: String(index),
      label,
      glyph: 'calendar',
    };
    if (index < NUMBERED) option.key = String(index + 1);
    return option;
  });
  const pickedIndex = await flow.menu.select(slotOptions, {
    prompt: `Choose opening for ${fullName} (${flow.request.requested_appointment_type_name})`,
  });
  if (typeof pickedIndex !== 'string') throw new MenuCancel();
  const slot = slots[Number.parseInt(pickedIndex, 10)];
  if (slot === undefined) throw new MenuCancel();

  await confirmWith(
    flow,
    { id: SAVE, label: `Accept & book ${fullName}`, glyph: 'check' },
    `Create patient ${fullName} and book ${slot.appointment_type_name} with ${slot.provider_name} at ${slot.starts_local.slice(0, 16).replace('T', ' ')}?`,
  );
  const accepted = await flow.accept(flow.request.id, {
    idempotency_key: flow.newKey(),
    starts_local: slot.starts_local,
    minutes: slot.minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
    double_booking_override: null,
  });
  return { accepted, slot };
}
