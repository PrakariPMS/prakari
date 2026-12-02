import type {
  DailyExceptionsFeedPayload,
  ExceptionActionPayload,
  ExceptionKindPayload,
  ExceptionSeverityPayload,
  ExceptionThresholdPayload,
  ExceptionThresholdUpdateRequest,
} from '../api/types.ts';

export type ExceptionCategoryMeta = {
  kind: ExceptionKindPayload;
  label: string;
  shortLabel: string;
  requiredPermissions: readonly string[];
  unitLabel: string;
};

export const EXCEPTION_CATEGORIES: readonly ExceptionCategoryMeta[] = [
  {
    kind: 'unconfirmed_visits',
    label: 'Unconfirmed visits',
    shortLabel: 'Unconfirmed',
    requiredPermissions: ['schedule.view', 'patient.view'],
    unitLabel: 'days before visit',
  },
  {
    kind: 'unacknowledged_medical_alerts',
    label: 'Medical alerts',
    shortLabel: 'Med alerts',
    requiredPermissions: ['schedule.view', 'chart.view', 'patient.view'],
    unitLabel: 'days before visit',
  },
  {
    kind: 'overdue_lab_cases',
    label: 'Overdue lab cases',
    shortLabel: 'Lab cases',
    requiredPermissions: ['schedule.view', 'chart.view', 'patient.view'],
    unitLabel: 'days overdue',
  },
  {
    kind: 'eligibility_reverification',
    label: 'Eligibility reverification',
    shortLabel: 'Eligibility',
    requiredPermissions: ['schedule.view', 'patient.view', 'claim.view'],
    unitLabel: 'days before visit',
  },
  {
    kind: 'unsigned_clinical_notes',
    label: 'Unsigned clinical notes',
    shortLabel: 'Unsigned notes',
    requiredPermissions: ['note.view', 'patient.view'],
    unitLabel: 'days unsigned',
  },
  {
    kind: 'aged_or_denied_claims',
    label: 'Aged or denied claims',
    shortLabel: 'Claims',
    requiredPermissions: ['claim.view', 'patient.view'],
    unitLabel: 'days aged',
  },
  {
    kind: 'overdue_payment_plans',
    label: 'Overdue payment plans',
    shortLabel: 'Payment plans',
    requiredPermissions: ['money.view_ledger', 'patient.view'],
    unitLabel: 'days past due',
  },
  {
    kind: 'integration_sync_failures',
    label: 'Integration sync failures',
    shortLabel: 'Integrations',
    requiredPermissions: ['setup.office'],
    unitLabel: 'failed records',
  },
  {
    kind: 'overdue_staff_tasks',
    label: 'Overdue staff tasks',
    shortLabel: 'Staff tasks',
    requiredPermissions: ['schedule.view'],
    unitLabel: 'days overdue',
  },
];

export const EXCEPTION_SEVERITIES: readonly { id: ExceptionSeverityPayload; label: string }[] = [
  { id: 'urgent', label: 'Urgent' },
  { id: 'important', label: 'Important' },
  { id: 'fyi', label: 'FYI' },
];

export function categoryMetaOf(kind: ExceptionKindPayload): ExceptionCategoryMeta {
  return (
    EXCEPTION_CATEGORIES.find((entry) => entry.kind === kind) ?? {
      kind,
      label: kind,
      shortLabel: kind,
      requiredPermissions: [],
      unitLabel: 'days',
    }
  );
}

export function visibleCategoriesFor(
  permissions: readonly string[],
  presentKinds: ReadonlySet<ExceptionKindPayload>,
): readonly ExceptionCategoryMeta[] {
  const held = new Set(permissions);
  return EXCEPTION_CATEGORIES.filter(
    (entry) =>
      presentKinds.has(entry.kind) ||
      entry.requiredPermissions.every((permission) => held.has(permission)),
  );
}

export function exceptionActionLabel(action: ExceptionActionPayload): string {
  switch (action) {
    case 'confirm_visit':
      return 'Confirm visit';
    case 'open_schedule':
      return 'Open schedule';
    case 'verify_coverage':
      return 'Verify coverage';
    case 'sign_note':
      return 'Sign note';
    case 'open_chart':
      return 'Open chart';
    case 'open_claims':
      return 'Open claims';
    case 'open_ledger':
      return 'Open ledger';
    case 'open_patient':
      return 'Open patient';
    case 'complete_task':
      return 'Complete task';
    case 'open_tasks':
      return 'Open tasks';
    case 'open_integrations':
      return 'Open integrations';
  }
}

export type ThresholdDraft = {
  fyi: string | number | null;
  important: string | number | null;
  urgent: string | number | null;
};

export type ThresholdDrafts = Record<ExceptionKindPayload, ThresholdDraft>;

export function draftsFromThresholds(
  thresholds: readonly ExceptionThresholdPayload[],
): ThresholdDrafts {
  const drafts = {} as ThresholdDrafts;
  for (const row of thresholds) {
    drafts[row.kind] = {
      fyi: String(row.fyi_threshold),
      important: String(row.important_threshold),
      urgent: String(row.urgent_threshold),
    };
  }
  return drafts;
}

function parseWholeNumber(raw: string | number | null | undefined): number {
  const text = String(raw ?? '').trim();
  if (!/^-?\d+$/.test(text)) return Number.NaN;
  return Number.parseInt(text, 10);
}

export function buildThresholdUpdates(
  originals: readonly ExceptionThresholdPayload[],
  drafts: ThresholdDrafts,
): { updates: ExceptionThresholdUpdateRequest[] } | { error: string } {
  const updates: ExceptionThresholdUpdateRequest[] = [];
  for (const row of originals) {
    const draft = drafts[row.kind];
    if (!draft) continue;
    const fyi = parseWholeNumber(draft.fyi);
    const important = parseWholeNumber(draft.important);
    const urgent = parseWholeNumber(draft.urgent);
    const meta = categoryMetaOf(row.kind);
    if (!Number.isInteger(fyi) || !Number.isInteger(important) || !Number.isInteger(urgent)) {
      return { error: `${meta.label}: enter whole numbers for all thresholds.` };
    }
    if (fyi < 0 || important < 0 || urgent < 0) {
      return { error: `${meta.label}: thresholds must be zero or positive.` };
    }
    const ordered =
      row.direction === 'aging'
        ? fyi <= important && important <= urgent
        : urgent <= important && important <= fyi;
    if (!ordered) {
      const rule =
        row.direction === 'aging'
          ? 'FYI <= Important <= Urgent'
          : 'Urgent <= Important <= FYI';
      return { error: `${meta.label}: thresholds must follow ${rule}.` };
    }
    if (
      fyi !== row.fyi_threshold ||
      important !== row.important_threshold ||
      urgent !== row.urgent_threshold
    ) {
      updates.push({
        kind: row.kind,
        fyi_threshold: fyi,
        important_threshold: important,
        urgent_threshold: urgent,
      });
    }
  }
  if (updates.length === 0) {
    return { error: 'Change at least one threshold before saving.' };
  }
  return { updates };
}

export type ExceptionsBadgeCounts = {
  urgent: number;
  important: number;
  fyi: number;
  total: number;
};

export function badgeCountsFromFeed(
  feed: DailyExceptionsFeedPayload | null,
): ExceptionsBadgeCounts | null {
  if (feed === null) return null;
  return {
    urgent: feed.urgent_count,
    important: feed.important_count,
    fyi: feed.fyi_count,
    total: feed.items.length,
  };
}
