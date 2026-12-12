import type {
  BasisPayload,
  ChartSummaryPayload,
  OutgoingReferralPayload,
  ReferralStatePayload,
  ReferralUrgencyPayload,
  SummaryPlanItemPayload,
  SummaryPlanPayload,
  SummaryPlanPhasePayload,
  SummaryPredeterminationItemPayload,
  SummaryPredeterminationPayload,
  SummaryPredeterminationRequestPayload,
} from '../api/types.ts';
import { formatCents } from '../menu/ledger.ts';
import { shortDate } from '../time.ts';
import { dollars } from './banner.ts';
import { dueDay, labLines, monthAndDay, type FooterLine } from './labCase.ts';
import { romanStage } from './perioSummary.ts';

export type PlanItemState = 'planned' | 'accepted' | 'declined' | 'completed';

export type BasisMark = {
  word: 'est.' | 'DHMO' | 'Frequency limit' | 'EOB' | 'unknown';
  title: string;
};

export type ItemPrice = {
  parts: string[];
  mark: BasisMark | null;
};

export type PlanLine = {
  key: string;
  text: string;
  mark: BasisMark | null;
  state: PlanItemState;
  stateText: string;
  declinedNote: string | null;
  optionNote: string | null;
  predeterminationNote: string | null;
  predeterminationReduced: boolean;
};

export type PlanPhase = { phase: number; heading: string; estimate: string | null; lines: PlanLine[] };

export const PLAN_NOT_AVAILABLE = 'Plan, fees and acceptance are not available yet.';
export const NO_PLAN = 'No treatment plan.';
export const NO_NEXT_VISIT = 'No next visit booked';

export function itemState(
  item: Pick<SummaryPlanItemPayload, 'completed_on' | 'specialist_completed_on' | 'decision' | 'status'>,
): PlanItemState {
  if (item.completed_on != null || item.specialist_completed_on != null) return 'completed';
  if (item.decision?.decision === 'declined') return 'declined';
  if (item.decision?.decision === 'accepted' || item.status === 'accepted') return 'accepted';
  return 'planned';
}

const STATE_TEXT: Readonly<Record<Exclude<PlanItemState, 'completed'>, string>> = {
  planned: 'Planned',
  accepted: 'Accepted',
  declined: 'Declined',
};

function targetText(target: string | null): string {
  if (target === null) return '';
  return /^\d+$/.test(target) ? `#${target}` : target;
}

export function itemName(item: SummaryPlanItemPayload): string {
  return [targetText(item.target), item.code, item.label].filter((part) => part !== '').join(' ');
}

export function basisMark(basis: BasisPayload | null): BasisMark | null {
  if (basis === null || basis.kind === 'self_pay') return null;
  if (basis.kind === 'estimate') return { word: 'est.', title: `Estimate: ${basis.note}` };
  if (basis.kind === 'dhmo') return { word: 'DHMO', title: `DHMO: ${basis.note}` };
  if (basis.kind === 'frequency_limit') return { word: 'Frequency limit', title: `Frequency limit: ${basis.note}` };
  if (basis.kind === 'from_eob') return { word: 'EOB', title: `From EOB: ${basis.note}` };
  return { word: 'unknown', title: `Unknown: ${basis.note}` };
}

export function itemPrice(item: SummaryPlanItemPayload): ItemPrice {
  const parts: string[] = [];
  if (item.fee_cents !== null) parts.push(dollars(item.fee_cents));
  const mark = basisMark(item.estimate_basis);
  if (item.estimate !== null && (mark === null || mark.word !== 'unknown')) {
    parts.push(`patient ${dollars(item.estimate.patient_cents)}`);
  }
  return { parts, mark };
}

export function itemText(item: SummaryPlanItemPayload): string {
  const parts = [targetText(item.target), [item.code, item.label].filter((part) => part !== '').join(' ')];
  return [...parts, ...itemPrice(item).parts].filter((part) => part !== '').join(' · ');
}

function monthAndYear(date: string): string {
  return shortDate(date).replace(/ \d{1,2},/, '');
}

export function declinedNote(decision: SummaryPlanItemPayload['decision']): string | null {
  if (decision === null || decision.decision !== 'declined') return null;
  const parts = [`Declined ${monthAndDay(decision.decided_on)}`];
  if (decision.reason !== null && decision.reason !== '') parts.push(decision.reason);
  if (decision.follow_up_on !== null) parts.push(`follow up ${monthAndYear(decision.follow_up_on)}`);
  return parts.join(' · ');
}

function stateTextOf(item: SummaryPlanItemPayload, state: PlanItemState): string {
  if (state === 'completed') {
    if (item.specialist_completed_on != null) {
      const by = item.specialist_completed_by ?? 'Specialist';
      return `Completed by specialist (${by}, ${item.specialist_completed_on})`;
    }
    return `Completed ${item.completed_on}`;
  }
  if (state === 'accepted') {
    return item.decision?.decision === 'accepted'
      ? `Accepted ${monthAndDay(item.decision.decided_on)}`
      : STATE_TEXT.accepted;
  }
  return STATE_TEXT[state];
}

function optionNote(item: SummaryPlanItemPayload, leads: ReadonlySet<string>): string | null {
  if (item.alternative_to === null && !leads.has(item.plan_item_id)) return null;
  const parts = ['Option', item.counted ? 'in the totals' : 'not in the totals'];
  if (item.longevity_note !== null) parts.push(`expected longevity ${item.longevity_note}`);
  return parts.join(' · ');
}

function itemPredeterminationNote(
  planItemId: string,
  predeterminations: readonly SummaryPredeterminationPayload[],
  today: string,
): { note: string | null; reduced: boolean } {
  for (const predet of predeterminations) {
    if (predet.expired) continue;
    const item: SummaryPredeterminationItemPayload | undefined = predet.items.find(
      (candidate) => candidate.plan_item_id === planItemId,
    );
    if (
      item === undefined ||
      (item.approved_cents === null && item.patient_portion_cents === null && !item.reduced)
    ) {
      continue;
    }
    const parts: string[] = [];
    if (item.approved_cents !== null) parts.push(`Approved ${formatCents(item.approved_cents)}`);
    if (item.patient_portion_cents !== null) parts.push(`Patient ${formatCents(item.patient_portion_cents)}`);
    if (item.coinsurance_pct !== null) parts.push(`${item.coinsurance_pct}% coinsurance`);
    if (item.reduced) {
      parts.push(item.reduction_reason !== null ? `Reduced · ${item.reduction_reason}` : 'Reduced');
    }
    parts.push(`exp ${dueDay(predet.expires_on, today)}`);
    return { note: parts.join(' · '), reduced: item.reduced };
  }
  return { note: null, reduced: false };
}

function planLine(
  item: SummaryPlanItemPayload,
  leads: ReadonlySet<string>,
  predeterminations: readonly SummaryPredeterminationPayload[],
  today: string,
): PlanLine {
  const state = itemState(item);
  const mark = itemPrice(item).mark;
  const predet = itemPredeterminationNote(item.plan_item_id, predeterminations, today);
  return {
    key: item.plan_item_id,
    text: mark !== null && mark.word === 'unknown' ? `${itemText(item)} · patient` : itemText(item),
    mark,
    state,
    stateText: stateTextOf(item, state),
    declinedNote: state === 'declined' ? declinedNote(item.decision) : null,
    optionNote: optionNote(item, leads),
    predeterminationNote: predet.note,
    predeterminationReduced: predet.reduced,
  };
}

export function phaseHeading(phase: SummaryPlanPhasePayload): string {
  const heading = `Phase ${phase.phase} · ${dollars(phase.fee_cents)}`;
  return phase.target_on === null ? heading : `${heading} · target ${shortDate(phase.target_on)}`;
}

function phaseEstimate(phase: SummaryPlanPhasePayload): string | null {
  if (phase.insurer_cents === null || phase.writeoff_cents === null || phase.patient_cents === null) return null;
  return `Insurance ${dollars(phase.insurer_cents)} · Write-off ${dollars(phase.writeoff_cents)} · Patient ${dollars(phase.patient_cents)}`;
}

export function planPhases(
  plan: Pick<SummaryPlanPayload, 'items' | 'phases'>,
  predeterminations: readonly SummaryPredeterminationPayload[] = [],
  today = '',
): PlanPhase[] {
  const leads = new Set(plan.items.flatMap((item) => (item.alternative_to === null ? [] : [item.alternative_to])));
  return plan.phases.map((phase) => ({
    phase: phase.phase,
    heading: phaseHeading(phase),
    estimate: phaseEstimate(phase),
    lines: plan.items
      .filter((item) => item.phase === phase.phase)
      .map((item) => planLine(item, leads, predeterminations, today)),
  }));
}

export function predeterminationRequestLine(
  row: SummaryPredeterminationRequestPayload,
  today: string,
): FooterLine {
  const key = `predetermination-request-${row.id}`;
  const sent = `Sent ${dueDay(row.sent_on, today)}`;
  const days = `${row.days_outstanding} ${row.days_outstanding === 1 ? 'day' : 'days'}`;
  const parts = [
    'Awaiting predetermination',
    `${row.carrier} ${row.plan_name}`,
    formatCents(row.submitted_cents),
    sent,
    ...(row.document_count > 0
      ? [`${row.document_count} ${row.document_count === 1 ? 'attachment' : 'attachments'}`]
      : []),
    days,
  ];
  return { key, text: parts.join(' · '), warning: false, testId: 'plan-predet-request' };
}

export function predeterminationRequestLines(
  rows: readonly SummaryPredeterminationRequestPayload[],
  today: string,
): FooterLine[] {
  return rows.map((row) => predeterminationRequestLine(row, today));
}

export function predeterminationLine(row: SummaryPredeterminationPayload, today: string): FooterLine {
  const key = `predetermination-${row.id}`;
  const expiry = dueDay(row.expires_on, today);
  if (row.expired) return { key, text: `Predetermination ${row.number} expired ${expiry}`, warning: true };
  const count = row.plan_item_ids.length;
  const items = `${count} ${count === 1 ? 'item' : 'items'}`;
  if (row.patient_portion_cents != null) {
    const text = `Predetermination ${row.number} · ${items} · Approved ${formatCents(row.approved_cents)} · Patient ${formatCents(row.patient_portion_cents)} · exp ${expiry}`;
    return { key, text, warning: false };
  }
  const text = `Predetermination ${row.number} · ${items} · approved ${dollars(row.approved_cents)} · expires ${expiry}`;
  return { key, text, warning: false };
}

export function predeterminationLines(rows: readonly SummaryPredeterminationPayload[], today: string): FooterLine[] {
  return rows.map((row) => predeterminationLine(row, today));
}

function planTotalsText(plan: SummaryPlanPayload): string {
  let accepted = 0;
  let deferred = 0;
  for (const item of plan.items) {
    const state = itemState(item);
    const fee = item.fee_cents ?? 0;
    if (state === 'accepted') accepted += fee;
    else if (state === 'declined' && item.decision !== null && item.decision.follow_up_on !== null && item.decision.follow_up_on !== '') {
      deferred += fee;
    }
  }
  return `Total ${dollars(plan.fee_cents)} · Accepted ${dollars(accepted)} · Deferred ${dollars(deferred)} · Unaccepted ${dollars(plan.unaccepted_cents)}`;
}

const URGENCY_LABEL: Readonly<Record<ReferralUrgencyPayload, string>> = {
  routine: 'Routine',
  soon: 'Soon',
  urgent: 'Urgent',
};

const REFERRAL_STATUS_LABEL: Readonly<Record<ReferralStatePayload, string>> = {
  sent: 'Sent',
  scheduled: 'Scheduled',
  completed: 'Completed',
  lost: 'Lost',
};

function referralStatusText(row: OutgoingReferralPayload, today: string): string {
  if (row.completed_on !== null) return `Completed ${row.completed_on}`;
  if (row.scheduled_on !== null) return `Scheduled ${dueDay(row.scheduled_on, today)}`;
  const label = REFERRAL_STATUS_LABEL[row.status];
  return row.allowed_actions.includes('schedule') ? `${label} ${dueDay(row.sent_on, today)}` : label;
}

export function perioDiagnosisText(summary: Pick<ChartSummaryPayload, 'perio_exams'>): string | null {
  const staged = summary.perio_exams.find((exam) => exam.stage !== null && exam.grade !== null);
  if (staged === undefined || staged.stage === null || staged.grade === null) return null;
  return `Periodontitis Stage ${romanStage(staged.stage)} Grade ${staged.grade} · diagnosed ${shortDate(staged.exam_on)}`;
}

export function referralLine(row: OutgoingReferralPayload, today: string): FooterLine {
  const parts = [`Referral · ${row.recipient_name} (${row.recipient_specialty})`];
  if (row.tooth !== null) parts.push(`#${row.tooth}`);
  parts.push(row.reason);
  if (row.perio_diagnosis_summary !== null) parts.push(row.perio_diagnosis_summary);
  parts.push(URGENCY_LABEL[row.urgency]);
  parts.push(referralStatusText(row, today));
  const attached: string[] = [];
  if (row.documents.length > 0) {
    attached.push(`${row.documents.length} ${row.documents.length === 1 ? 'document' : 'documents'}`);
  }
  if (row.note_id !== null) attached.push('note');
  if (row.insurance_summary !== null) attached.push('insurance');
  if (attached.length > 0) parts.push(`Attached: ${attached.join(', ')}`);
  if (row.report_summary !== null) parts.push(`Report: ${row.report_summary}`);
  const warning = row.allowed_actions.length === 0 && row.completed_on === null;
  return { key: `referral-${row.id}`, text: parts.join(' · '), warning, testId: 'plan-referral' };
}

export function referralLines(rows: readonly OutgoingReferralPayload[], today: string): FooterLine[] {
  return rows.map((row) => referralLine(row, today));
}

export function planFooter(summary: ChartSummaryPayload, today: string): FooterLine[] {
  const lines: FooterLine[] = [];
  if (summary.plan !== null) {
    lines.push({
      key: 'unaccepted',
      text: planTotalsText(summary.plan),
      warning: false,
    });
    if (summary.plan.max_note !== null) {
      lines.push({ key: 'max-note', text: summary.plan.max_note, warning: false, testId: 'plan-max-note' });
    }
  }
  lines.push(...labLines(summary.lab_cases, today));
  lines.push(...referralLines(summary.outgoing_referrals, today));
  lines.push(...predeterminationRequestLines(summary.predetermination_requests, today));
  lines.push(...predeterminationLines(summary.predeterminations, today));
  if (summary.next_visit_withheld) return lines;
  const next = summary.next_visit;
  lines.push({
    key: 'next-visit',
    text: next === null ? NO_NEXT_VISIT : `Next visit ${next.date} ${next.starts_local.slice(11, 16)}`,
    warning: false,
  });
  return lines;
}
