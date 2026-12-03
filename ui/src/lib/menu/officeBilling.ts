import type {
  FeeScheduleSummaryPayload,
  OfficeBillingConfigPayload,
  OfficePayload,
  SetOfficeBillingConfigRequest,
} from '../api/types.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class OfficeBillingStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'OfficeBillingStopped';
  }
}

export const NO_OFFICES_AVAILABLE = 'No offices available to configure.';
export const INVALID_TRAVEL_MINUTES = 'Travel time must be a whole number of minutes (0 to clear).';
const MAX_TRAVEL_MINUTES = 240;

export type OfficeBillingFlow = {
  menu: Pick<MenuSurface, 'wait' | 'select' | 'input' | 'typed'>;
  offices: () => Promise<OfficePayload[]>;
  read: (officeId: string) => Promise<OfficeBillingConfigPayload>;
  feeSchedules: () => Promise<FeeScheduleSummaryPayload[]>;
  save: (officeId: string, body: SetOfficeBillingConfigRequest) => Promise<OfficeBillingConfigPayload>;
  newKey: () => string;
};

export function officeBillingToast(saved: OfficeBillingConfigPayload): string {
  return `Saved billing and travel settings for ${saved.office_name}.`;
}

async function pickOffice(flow: OfficeBillingFlow): Promise<OfficePayload> {
  const list = await flow.menu.wait(flow.offices());
  if (list.length === 0) throw new OfficeBillingStopped(NO_OFFICES_AVAILABLE);
  if (list.length === 1 && list[0] !== undefined) return list[0];
  const options: SelectOption[] = list.map((office, index) => ({
    id: office.id,
    label: office.name,
    ...(index < 9 ? { key: String(index + 1) } : {}),
    glyph: 'rows',
  }));
  const picked = await flow.menu.select(options, { prompt: 'Office to configure' });
  if (typeof picked !== 'string') throw new MenuCancel();
  const found = list.find((office) => office.id === picked);
  if (found === undefined) throw new MenuCancel();
  return found;
}

export async function runSetOfficeBilling(
  flow: OfficeBillingFlow,
): Promise<OfficeBillingConfigPayload> {
  await Promise.resolve();
  const office = await pickOffice(flow);
  const current = await flow.menu.wait(flow.read(office.id));
  const fieldOptions: SelectOption[] = [
    {
      id: 'npi',
      label: 'Billing NPI',
      key: 'n',
      glyph: 'rows',
      description: current.billing_npi ?? 'Practice default',
    },
    {
      id: 'tax',
      label: 'Tax ID',
      key: 't',
      glyph: 'rows',
      description: current.tax_id ?? 'Practice default',
    },
    {
      id: 'fee',
      label: 'Default fee schedule',
      key: 'f',
      glyph: 'rows',
      description: current.default_fee_schedule_id ?? 'Practice default',
    },
    {
      id: 'travel',
      label: 'Inter-office travel minutes',
      key: 'r',
      glyph: 'clock',
      description:
        current.require_inter_office_travel_minutes === null
          ? 'Optional (override allowed)'
          : `${current.require_inter_office_travel_minutes} min (required)`,
    },
  ];
  const field = await flow.menu.select(fieldOptions, { prompt: `${office.name} · Billing & travel` });
  if (typeof field !== 'string') throw new MenuCancel();

  const next: Omit<SetOfficeBillingConfigRequest, 'idempotency_key'> = {
    billing_npi: current.billing_npi,
    tax_id: current.tax_id,
    default_fee_schedule_id: current.default_fee_schedule_id,
    require_inter_office_travel_minutes: current.require_inter_office_travel_minutes,
  };
  let summary = '';

  if (field === 'npi') {
    const raw = (
      await flow.menu.input('Billing NPI (leave blank to clear)', {
        initial: current.billing_npi ?? '',
      })
    ).trim();
    next.billing_npi = raw === '' ? null : raw;
    summary = next.billing_npi === null ? 'Clear billing NPI' : `Set billing NPI to ${next.billing_npi}`;
  } else if (field === 'tax') {
    const raw = (
      await flow.menu.input('Tax ID (leave blank to clear)', {
        initial: current.tax_id ?? '',
      })
    ).trim();
    next.tax_id = raw === '' ? null : raw;
    summary = next.tax_id === null ? 'Clear tax ID' : `Set tax ID to ${next.tax_id}`;
  } else if (field === 'fee') {
    const schedules = await flow.menu.wait(flow.feeSchedules());
    const options: SelectOption[] = [
      { id: '__none__', label: 'Use practice default', key: '0', glyph: 'x' },
      ...schedules.map((schedule, index) => ({
        id: schedule.id,
        label: schedule.name,
        ...(index < 9 ? { key: String(index + 1) } : {}),
        glyph: 'rows',
      })),
    ];
    const picked = await flow.menu.select(options, { prompt: 'Default fee schedule' });
    if (typeof picked !== 'string') throw new MenuCancel();
    next.default_fee_schedule_id = picked === '__none__' ? null : picked;
    const chosenName = schedules.find((s) => s.id === picked)?.name ?? 'practice default';
    summary = `Set default fee schedule to ${chosenName}`;
  } else if (field === 'travel') {
    const raw = await flow.menu.typed('Required inter-office travel minutes (0 to allow overrides)', {
      kind: 'number',
    });
    if (raw === null) throw new MenuCancel();
    const minutes = Number(raw);
    if (!Number.isInteger(minutes) || minutes < 0 || minutes > MAX_TRAVEL_MINUTES) {
      throw new OfficeBillingStopped(INVALID_TRAVEL_MINUTES);
    }
    next.require_inter_office_travel_minutes = minutes === 0 ? null : minutes;
    summary =
      minutes === 0
        ? 'Allow cross-office overrides without required travel time'
        : `Require ${minutes} min inter-office travel buffer`;
  } else {
    throw new MenuCancel();
  }

  await confirmWith(
    flow,
    { id: 'save', label: summary, glyph: 'check' },
    `Save ${office.name} settings?`,
  );
  return flow.save(office.id, { idempotency_key: flow.newKey(), ...next });
}
