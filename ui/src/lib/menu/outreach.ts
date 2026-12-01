import type { OutreachReasonPayload } from '../api/types.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, type NoteFlow } from './notes.ts';

export const PROMPT_OUTREACH = 'Outreach';
export const PROMPT_STOP_OUTREACH = 'Stop outreach';
export const PROMPT_RESUME_OUTREACH = 'Resume outreach';

const RESUME = 'resume';

export const REASON_LABEL: Readonly<Record<OutreachReasonPayload, string>> = {
  moved: 'Moved away',
  deceased: 'Deceased',
  do_not_contact: 'Do not contact',
  declined_recall: 'Declined recall',
};

const OPTIONS: readonly SelectOption[] = [
  { id: 'moved', label: REASON_LABEL.moved, key: 'm', glyph: 'user' },
  { id: 'deceased', label: REASON_LABEL.deceased, key: 'd', glyph: 'user' },
  { id: 'do_not_contact', label: REASON_LABEL.do_not_contact, key: 'n', glyph: 'x' },
  { id: 'declined_recall', label: REASON_LABEL.declined_recall, key: 'r', glyph: 'x' },
  { id: RESUME, label: 'Resume outreach', key: 'c', glyph: 'undo' },
];

export type OutreachFlow = {
  menu: Pick<NoteFlow['menu'], 'select' | 'input'>;
  patientName: string;
  save(reason: OutreachReasonPayload | null): Promise<void>;
};

export async function runOutreach(flow: OutreachFlow): Promise<string> {
  const chosen = await ask(flow, OPTIONS, PROMPT_OUTREACH);
  if (chosen === RESUME) {
    await confirm(flow, PROMPT_RESUME_OUTREACH, `Resume outreach to ${flow.patientName}?`);
    await flow.save(null);
    return `Resumed outreach to ${flow.patientName}.`;
  }
  const reason = chosen as OutreachReasonPayload;
  const words = REASON_LABEL[reason].toLowerCase();
  await confirm(
    flow,
    PROMPT_STOP_OUTREACH,
    `Stop outreach to ${flow.patientName}: ${words}? Off the recall and reactivation lists; record and ledger unchanged.`,
  );
  await flow.save(reason);
  return `Stopped outreach to ${flow.patientName}: ${words}.`;
}
