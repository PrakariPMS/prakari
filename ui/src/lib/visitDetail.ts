import type { BasisPayload } from './api/types.ts';
import { dueDay } from './chart/labCase.ts';
import { basisMark, type BasisMark } from './chart/planCard.ts';
import { clock, displayName } from './time.ts';

export type IdentityPart = { text: string; mono: boolean };

export function ageYears(birthDate: string, bookDate: string): number {
  const birth = birthDate.slice(0, 10);
  const book = bookDate.slice(0, 10);
  let years = Number(book.slice(0, 4)) - Number(birth.slice(0, 4));
  if (book.slice(5, 10) < birth.slice(5, 10)) years -= 1;
  return years;
}

export function identityParts(
  card: { birth_date: string | null; chart_number: string | null; plan_name: string | null },
  bookDate: string,
): IdentityPart[] {
  const parts: IdentityPart[] = [];
  if (card.birth_date !== null) {
    parts.push({ text: `${ageYears(card.birth_date, bookDate)} y`, mono: false });
    parts.push({ text: `DOB ${card.birth_date.slice(0, 10)}`, mono: false });
  }
  if (card.chart_number === null) {
    parts.push({ text: 'No chart number', mono: false });
  } else if (card.chart_number !== '') {
    parts.push({ text: card.chart_number, mono: true });
  }
  if (card.plan_name !== null && card.plan_name !== '') {
    parts.push({ text: card.plan_name, mono: false });
  }
  return parts;
}

export function identityLine(
  card: { birth_date: string | null; chart_number: string | null; plan_name: string | null },
  bookDate: string,
): string {
  return identityParts(card, bookDate)
    .map((part) => part.text)
    .join(' · ');
}

export function balanceText(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  const dollars = Math.floor(magnitude / 100);
  const rest = String(magnitude % 100).padStart(2, '0');
  return `Balance ${sign}$${dollars}.${rest}`;
}

export function labText(
  lab: {
    stage: string;
    overdue: boolean;
    due_on: string | null;
    items_text?: string;
    lab_name?: string;
    lab_phone?: string | null;
  },
  bookDate: string,
): string {
  if (lab.stage === 'received') return 'Lab received';
  const due = lab.due_on === null ? '' : ` · due ${dueDay(lab.due_on, bookDate)}`;
  if (lab.overdue) {
    const parts = ['Lab not back'];
    if (lab.items_text != null && lab.items_text !== '') parts.push(lab.items_text);
    if (lab.lab_name != null && lab.lab_name !== '') {
      parts.push(lab.lab_phone != null && lab.lab_phone !== '' ? `${lab.lab_name} ${lab.lab_phone}` : lab.lab_name);
    }
    if (lab.due_on !== null) parts.push(`due ${dueDay(lab.due_on, bookDate)}`);
    return parts.join(' · ');
  }
  if (lab.stage === 'sent') return `Lab sent${due}`;
  if (lab.stage === 'at_lab') return `Lab at lab${due}`;
  if (lab.stage === 'shipped') return `Lab shipped${due}`;
  return `Lab ${lab.stage}${due}`;
}

export function labCallText(
  lab: { call_name: string | null; call_phone: string | null },
  privacy = false,
): string | null {
  if (lab.call_name === null || lab.call_name === '') return null;
  const guardianPrefix = 'Guardian: ';
  const shown = lab.call_name.startsWith(guardianPrefix)
    ? `${guardianPrefix}${displayName(lab.call_name.slice(guardianPrefix.length), privacy)}`
    : displayName(lab.call_name, privacy);
  if (lab.call_phone === null || lab.call_phone === '') return `Call ${shown}`;
  return `Call ${shown} ${lab.call_phone}`;
}

export function visitStartClock(startsLocal: string): string {
  const minutes = Number(startsLocal.slice(11, 13)) * 60 + Number(startsLocal.slice(14, 16));
  return clock(minutes);
}

export function sentLabDueOn(lab: { stage: string; due_on: string | null } | null): string | null {
  if (lab === null || lab.stage === 'received') return null;
  return lab.due_on;
}

export function alertPills(alerts: readonly string[], medicalAlert: boolean): string[] {
  if (alerts.length > 0) return [...alerts];
  if (medicalAlert) return ['Medical alert'];
  return [];
}

export type PlanBlock = {
  lines: string[];
  estimate: string | null;
  mark: BasisMark | null;
};

type PlanRow = {
  target: string | null;
  code: string;
  label: string;
  fee_cents: number | null;
  patient_cents: number | null;
  estimate_basis?: BasisPayload | null;
};

const BASIS_RANK = { unknown: 0, estimate: 1, dhmo: 1, frequency_limit: 2, self_pay: 3, from_eob: 4 } as const;

function weakestBasis(items: readonly PlanRow[]): BasisPayload | null {
  const present = items.flatMap((item) => (item.estimate_basis == null ? [] : [item.estimate_basis]));
  if (present.length === 0) return null;
  return present.reduce((best, basis) => (BASIS_RANK[basis.kind] < BASIS_RANK[best.kind] ? basis : best));
}

export function patientEstimateCents(
  items: readonly { patient_cents: number | null; estimate_basis?: BasisPayload | null }[],
): number | null {
  let sum = 0;
  let known = false;
  for (const item of items) {
    if (item.estimate_basis == null || item.patient_cents === null) continue;
    known = true;
    sum += item.patient_cents;
  }
  return known ? sum : null;
}

export function patientEstimateText(cents: number): string {
  return signedDollars(cents);
}

export function planItemLine(item: {
  target: string | null;
  code: string;
  label: string;
  fee_cents: number | null;
}): string {
  const parts: string[] = [];
  if (item.target !== null && item.target !== '') {
    parts.push(/^\d+$/.test(item.target) ? `#${item.target}` : item.target);
  }
  if (item.code !== '') parts.push(item.code);
  if (item.label !== '') parts.push(item.label);
  if (item.fee_cents !== null) parts.push(signedDollars(item.fee_cents));
  return parts.join(' · ');
}

export function planBlock(items: readonly PlanRow[]): PlanBlock | null {
  if (items.length === 0) return null;
  const lines = items.map((item) => planItemLine(item));
  const priced = items.filter((item) => item.fee_cents !== null);
  const chosen = weakestBasis(priced.length > 0 ? priced : items);
  if (chosen === null) return { lines, estimate: null, mark: null };
  const mark = basisMark(chosen);
  const cents = mark !== null && mark.word === 'unknown' ? null : patientEstimateCents(items);
  return { lines, estimate: cents === null ? null : patientEstimateText(cents), mark };
}

function signedDollars(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  const dollars = Math.floor(magnitude / 100);
  const rest = String(magnitude % 100).padStart(2, '0');
  return `${sign}$${dollars}.${rest}`;
}

export function visitProvider(segments: readonly { role: string; provider_name: string }[]): string {
  const names = (role: string) => {
    const seen = new Set<string>();
    const list: string[] = [];
    for (const segment of segments) {
      if (segment.role !== role || seen.has(segment.provider_name)) continue;
      seen.add(segment.provider_name);
      list.push(segment.provider_name);
    }
    return list;
  };
  const dentists = names('dentist');
  if (dentists.length > 0) return dentists.join(', ');
  const hygienists = names('hygienist');
  if (hygienists.length > 0) return hygienists.join(', ');
  return '';
}
