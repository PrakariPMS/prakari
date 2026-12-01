import type { SummaryLabCasePayload } from '../api/types.ts';
import { shortDate } from '../time.ts';

export type LabGroup = {
  key: string;
  itemTexts: string[];
  labName: string;
  stage: string;
  dueOn: string;
  receivedOn: string | null;
  overdue: boolean;
  costCents: number | null;
  marginCents: number | null;
};

export type FooterLine = { key: string; text: string; warning: boolean; testId?: string };

export const LAB_NOT_BACK = 'Lab not back';

export function labMoney(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const amount = (Math.abs(cents) / 100).toLocaleString('en-US', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
  return `${sign}$${amount}`;
}

export function monthAndDay(date: string): string {
  return shortDate(date).replace(/, \d{4}$/, '');
}

export function dueDay(date: string, today: string): string {
  const text = shortDate(date);
  return date.slice(0, 4) === today.slice(0, 4) ? text.slice(0, text.lastIndexOf(',')) : text;
}

export function labGroups(cases: readonly SummaryLabCasePayload[]): LabGroup[] {
  return cases.map((item) => ({
    key: item.id,
    itemTexts: item.items.map((entry) => entry.item_text),
    labName: item.lab_name,
    stage: item.stage,
    dueOn: item.due_on,
    receivedOn: item.received_on,
    overdue: item.overdue,
    costCents: item.cost_cents,
    marginCents: item.margin_cents,
  }));
}

export function groupItems(group: LabGroup): string {
  return group.itemTexts.join(', ');
}

export function overdueDetail(group: LabGroup, today: string): string {
  return `${groupItems(group)} · due ${dueDay(group.dueOn, today)}`;
}

function stageLabel(stage: string): string {
  if (stage === 'at_lab') return 'At lab';
  if (stage === 'shipped') return 'Shipped';
  return 'Sent';
}

function costSuffix(group: LabGroup): string {
  if (group.costCents === null) return '';
  const cost = `Lab ${labMoney(group.costCents)}`;
  return group.marginCents === null ? ` · ${cost}` : ` · ${cost} · margin ${labMoney(group.marginCents)}`;
}

export function labLine(group: LabGroup, today: string): FooterLine {
  const items = groupItems(group);
  const key = group.key;
  const suffix = costSuffix(group);
  if (group.overdue) return { key, text: `${LAB_NOT_BACK} · ${overdueDetail(group, today)}${suffix}`, warning: true };
  if (group.receivedOn !== null) {
    return { key, text: `Lab back ${dueDay(group.receivedOn, today)} · ${items}${suffix}`, warning: false };
  }
  return {
    key,
    text: `Lab · ${items} · ${group.labName} · due ${dueDay(group.dueOn, today)} · ${stageLabel(group.stage)}${suffix}`,
    warning: false,
  };
}

export function labLines(cases: readonly SummaryLabCasePayload[], today: string): FooterLine[] {
  return labGroups(cases).map((group) => labLine(group, today));
}
