export type ReliabilityDisplaySummary = {
  effective_misses: number;
  window_months: number;
  no_show_count: number;
  late_cancel_count: number;
  consecutive_kept_visits: number;
};

export type ReliabilityDisplayWarning = {
  message: string;
};

export function reliabilityPillText(
  summary: Pick<ReliabilityDisplaySummary, 'effective_misses' | 'window_months'> | null | undefined,
  privacy: boolean,
): string | null {
  if (privacy || summary == null || summary.effective_misses <= 0) return null;
  return `${summary.effective_misses} missed · ${summary.window_months} mo`;
}

export function reliabilityBreakdownText(
  summary: Pick<ReliabilityDisplaySummary, 'no_show_count' | 'late_cancel_count' | 'consecutive_kept_visits'>,
): string {
  const noShowWord = summary.no_show_count === 1 ? 'no-show' : 'no-shows';
  const lateCancelWord = summary.late_cancel_count === 1 ? 'late cancel' : 'late cancels';
  return `${summary.no_show_count} ${noShowWord} · ${summary.late_cancel_count} ${lateCancelWord} · ${summary.consecutive_kept_visits} kept since`;
}

export function reliabilityWarningSuffix(
  warning: ReliabilityDisplayWarning | null | undefined,
  privacy: boolean,
): string {
  if (privacy || warning == null || warning.message === '') return '';
  return ' ' + warning.message;
}
