import type { ContactOutcomePayload } from '../api/types.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, type NoteFlow } from './notes.ts';

export const PROMPT_CONTACT_OUTCOME = 'Contact outcome';
export const PROMPT_DECLINED_RECALL = 'Stop recall outreach';

export const OUTCOME_LABEL: Readonly<Record<ContactOutcomePayload, string>> = {
  will_call: 'Will call',
  left_message: 'Left message',
  no_answer: 'No answer',
  declined: 'Declined recall',
  booked: 'Booked',
};

const OPTIONS: readonly SelectOption[] = [
  { id: 'will_call', label: OUTCOME_LABEL.will_call, key: 'w', glyph: 'clock' },
  { id: 'left_message', label: OUTCOME_LABEL.left_message, key: 'm', glyph: 'clock' },
  { id: 'no_answer', label: OUTCOME_LABEL.no_answer, key: 'n', glyph: 'clock' },
  { id: 'declined', label: OUTCOME_LABEL.declined, key: 'x', glyph: 'x' },
];

export const PROMPT_FOLLOW_UP_CALL = 'Follow-up call';
export const DECLINED_TREATMENT_LABEL = 'Declined treatment';

const FOLLOW_UP_OPTIONS: readonly SelectOption[] = [
  { id: 'will_call', label: OUTCOME_LABEL.will_call, key: 'w', glyph: 'clock' },
  { id: 'left_message', label: OUTCOME_LABEL.left_message, key: 'm', glyph: 'clock' },
  { id: 'no_answer', label: OUTCOME_LABEL.no_answer, key: 'n', glyph: 'clock' },
  { id: 'declined', label: DECLINED_TREATMENT_LABEL, key: 'x', glyph: 'x' },
];

export type FollowUpCallFlow = {
  menu: Pick<NoteFlow['menu'], 'select' | 'input'>;
  patientName: string;
  record(outcome: ContactOutcomePayload): Promise<void>;
};

export async function runFollowUpCall(flow: FollowUpCallFlow): Promise<string> {
  const outcome = (await ask(flow, FOLLOW_UP_OPTIONS, PROMPT_FOLLOW_UP_CALL)) as ContactOutcomePayload;
  await flow.record(outcome);
  const label = outcome === 'declined' ? DECLINED_TREATMENT_LABEL : OUTCOME_LABEL[outcome];
  return `Recorded treatment follow-up: ${label.toLowerCase()} for ${flow.patientName}.`;
}

export type RecallOutcomeFlow = {
  menu: Pick<NoteFlow['menu'], 'select' | 'input'>;
  patientName: string;
  record(outcome: ContactOutcomePayload): Promise<void>;
};

export async function runRecallOutcome(flow: RecallOutcomeFlow): Promise<string> {
  const outcome = (await ask(flow, OPTIONS, PROMPT_CONTACT_OUTCOME)) as ContactOutcomePayload;
  if (outcome === 'declined') {
    await confirm(
      flow,
      PROMPT_DECLINED_RECALL,
      `Stop recall outreach to ${flow.patientName}: declined recall? The patient record is kept.`,
    );
  }
  await flow.record(outcome);
  return `Recorded ${OUTCOME_LABEL[outcome].toLowerCase()} for ${flow.patientName}.`;
}
