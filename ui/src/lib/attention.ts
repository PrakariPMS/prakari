import type { AppointmentPayload } from './api/types.ts';
import type { SelectOption } from './menu/model.ts';

export type AttentionQueue = 'unconfirmed' | 'time_review' | 'medical_alert' | 'lab_overdue';

export type QueueSummary = { queue: AttentionQueue; label: string; count: number };

const QUEUES: readonly { queue: AttentionQueue; label: string; key: string; glyph: string }[] = [
  { queue: 'unconfirmed', label: 'Unconfirmed', key: 'u', glyph: 'check' },
  { queue: 'time_review', label: 'Time needs review', key: 't', glyph: 'clock' },
  { queue: 'medical_alert', label: 'Medical alert review', key: 'm', glyph: 'eye' },
  { queue: 'lab_overdue', label: 'Lab not back', key: 'l', glyph: 'clock' },
];

function matches(card: AppointmentPayload, queue: AttentionQueue): boolean {
  if (queue === 'unconfirmed') {
    return card.confirmation === 'unconfirmed' && card.allowed_actions.includes('confirm');
  }
  if (queue === 'time_review') return card.time_review;
  if (queue === 'lab_overdue') return card.lab?.overdue === true;
  return card.medical_alert;
}

export function attentionIds(cards: readonly AppointmentPayload[], queue: AttentionQueue): Set<string> {
  return new Set(cards.filter((card) => matches(card, queue)).map((card) => card.appointment_id));
}

export function attentionLabel(queue: AttentionQueue): string {
  return QUEUES.find((entry) => entry.queue === queue)?.label ?? queue;
}

export function attentionQueues(cards: readonly AppointmentPayload[]): QueueSummary[] {
  return QUEUES.map((entry) => ({
    queue: entry.queue,
    label: entry.label,
    count: attentionIds(cards, entry.queue).size,
  }));
}

export function attentionOptions(cards: readonly AppointmentPayload[]): SelectOption[] {
  const counts = attentionQueues(cards);
  return QUEUES.flatMap((entry) => {
    const count = counts.find((summary) => summary.queue === entry.queue)?.count ?? 0;
    if (count === 0) return [];
    return [{ id: entry.queue, label: `${entry.label} (${count})`, glyph: entry.glyph, key: entry.key }];
  });
}

export function dimmedIds(cards: readonly AppointmentPayload[], queue: AttentionQueue | null): Set<string> {
  if (queue === null) return new Set();
  const kept = attentionIds(cards, queue);
  return new Set(cards.filter((card) => !kept.has(card.appointment_id)).map((card) => card.appointment_id));
}
