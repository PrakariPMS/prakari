import type { AnalyticsGoalsPayload, SetAnalyticsGoalsRequest } from '../api/types.ts';
import { MenuCancel, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class AnalyticsGoalsStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'AnalyticsGoalsStopped';
  }
}

export const INVALID_GOAL_AMOUNT = 'Monthly production goal must be a positive dollar amount (or 0 to clear).';
export const INVALID_PERCENT_TARGET = 'Target percentage must be a whole number from 1 to 100 (or blank to clear).';
export const INVALID_NO_SHOW_LIMIT = 'No-show rate limit must be a whole number from 0 to 100 (or blank to clear).';

export type AnalyticsGoalsFlow = {
  menu: Pick<MenuSurface, 'wait' | 'select' | 'input' | 'typed'>;
  read: () => Promise<AnalyticsGoalsPayload>;
  save: (body: SetAnalyticsGoalsRequest) => Promise<AnalyticsGoalsPayload>;
  newKey: () => string;
};

export function formatAnalyticsCents(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  const dollars = Math.floor(magnitude / 100).toLocaleString('en-US');
  const rest = String(magnitude % 100).padStart(2, '0');
  return `${sign}$${dollars}.${rest}`;
}

export function formatBasisPoints(bp: number | null): string {
  if (bp === null) return '—';
  return `${(bp / 100).toFixed(1)}%`;
}

export function formatDeltaCents(delta: number | null): string {
  if (delta === null) return '—';
  if (delta === 0) return '$0.00';
  return delta > 0 ? `+${formatAnalyticsCents(delta)}` : formatAnalyticsCents(delta);
}

export function formatDeltaBp(delta: number | null): string {
  if (delta === null) return '—';
  const sign = delta > 0 ? '+' : '';
  return `${sign}${(delta / 100).toFixed(1)} pp`;
}

export function formatDeltaCount(delta: number | null): string {
  if (delta === null) return '—';
  return delta > 0 ? `+${delta}` : String(delta);
}

const FLAG_LABELS: Readonly<Record<string, string>> = {
  unconfirmed: 'Unconfirmed',
  missing_forms: 'Missing forms',
  verify_coverage: 'Verify coverage',
  lab_overdue: 'Lab overdue',
  medical_alert: 'Medical alert',
  balance_due: 'Balance due',
  reliability_watch: 'Reliability watch',
};

export function huddleFlagLabel(flag: string): string {
  return FLAG_LABELS[flag] ?? flag.replaceAll('_', ' ');
}

export function analyticsGoalsToast(): string {
  return 'Saved practice analytics goals.';
}

type PercentField =
  | 'collection_rate_target_pct'
  | 'case_acceptance_target_pct'
  | 'hygiene_reappointment_target_pct'
  | 'schedule_utilization_target_pct';

function pctDesc(value: number | null, suffix = '%'): string {
  return value === null ? 'Not set' : `${value}${suffix}`;
}

export async function runSetAnalyticsGoals(flow: AnalyticsGoalsFlow): Promise<AnalyticsGoalsPayload> {
  const current = await flow.menu.wait(flow.read());
  const options: SelectOption[] = [
    {
      id: 'monthly_production',
      label: 'Monthly production goal ($)',
      key: 'm',
      glyph: 'rows',
      description:
        current.monthly_production_goal_cents === null
          ? 'Not set'
          : formatAnalyticsCents(current.monthly_production_goal_cents),
    },
    {
      id: 'collection_rate_target_pct',
      label: 'Collection rate target (%)',
      key: 'c',
      glyph: 'check',
      description: pctDesc(current.collection_rate_target_pct),
    },
    {
      id: 'case_acceptance_target_pct',
      label: 'Case acceptance target (%)',
      key: 'a',
      glyph: 'check',
      description: pctDesc(current.case_acceptance_target_pct),
    },
    {
      id: 'hygiene_reappointment_target_pct',
      label: 'Hygiene reappointment target (%)',
      key: 'h',
      glyph: 'check',
      description: pctDesc(current.hygiene_reappointment_target_pct),
    },
    {
      id: 'schedule_utilization_target_pct',
      label: 'Schedule utilization target (%)',
      key: 'u',
      glyph: 'clock',
      description: pctDesc(current.schedule_utilization_target_pct),
    },
    {
      id: 'no_show_rate_max_pct',
      label: 'No-show rate limit (%)',
      key: 'n',
      glyph: 'clock',
      description: pctDesc(current.no_show_rate_max_pct, '% max'),
    },
  ];
  const picked = await flow.menu.select(options, { prompt: 'Analytics goals' });
  if (typeof picked !== 'string') throw new MenuCancel();

  const next: AnalyticsGoalsPayload = { ...current };
  let summary = '';

  if (picked === 'monthly_production') {
    const raw = (
      await flow.menu.input('Monthly production goal in dollars (0 or blank to clear)', {
        initial:
          current.monthly_production_goal_cents === null
            ? ''
            : String(Math.round(current.monthly_production_goal_cents / 100)),
      })
    ).trim();
    if (raw === '' || raw === '0') {
      next.monthly_production_goal_cents = null;
      summary = 'Clear monthly production goal';
    } else {
      const dollars = Number(raw.replaceAll(',', '').replace(/^\$/, ''));
      const cents = Math.round(dollars * 100);
      if (!Number.isFinite(dollars) || cents <= 0 || cents > 10_000_000_000) {
        throw new AnalyticsGoalsStopped(INVALID_GOAL_AMOUNT);
      }
      next.monthly_production_goal_cents = cents;
      summary = `Set monthly production goal to ${formatAnalyticsCents(cents)}`;
    }
  } else if (picked === 'no_show_rate_max_pct') {
    const raw = (
      await flow.menu.input('Maximum no-show rate % (0 to 100, blank to clear)', {
        initial: current.no_show_rate_max_pct === null ? '' : String(current.no_show_rate_max_pct),
      })
    ).trim();
    if (raw === '') {
      next.no_show_rate_max_pct = null;
      summary = 'Clear no-show rate limit';
    } else {
      const pct = Number(raw);
      if (!Number.isInteger(pct) || pct < 0 || pct > 100) {
        throw new AnalyticsGoalsStopped(INVALID_NO_SHOW_LIMIT);
      }
      next.no_show_rate_max_pct = pct;
      summary = `Set no-show rate limit to ${pct}%`;
    }
  } else {
    const field = picked as PercentField;
    const label = options.find((opt) => opt.id === field)?.label ?? 'Target (%)';
    const raw = (
      await flow.menu.input(`${label} (1 to 100, blank to clear)`, {
        initial: current[field] === null ? '' : String(current[field]),
      })
    ).trim();
    if (raw === '') {
      next[field] = null;
      summary = `Clear ${label.toLowerCase()}`;
    } else {
      const pct = Number(raw);
      if (!Number.isInteger(pct) || pct < 1 || pct > 100) {
        throw new AnalyticsGoalsStopped(INVALID_PERCENT_TARGET);
      }
      next[field] = pct;
      summary = `Set ${label.toLowerCase()} to ${pct}%`;
    }
  }

  await confirmWith(
    flow,
    { id: 'save', label: summary, glyph: 'check' },
    'Save analytics goals?',
  );
  return flow.save({
    idempotency_key: flow.newKey(),
    monthly_production_goal_cents: next.monthly_production_goal_cents,
    collection_rate_target_pct: next.collection_rate_target_pct,
    case_acceptance_target_pct: next.case_acceptance_target_pct,
    hygiene_reappointment_target_pct: next.hygiene_reappointment_target_pct,
    schedule_utilization_target_pct: next.schedule_utilization_target_pct,
    no_show_rate_max_pct: next.no_show_rate_max_pct,
  });
}
