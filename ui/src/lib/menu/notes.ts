import type { ChartNotePayload, CoreCommandPayload } from '../api/types.ts';
import { clockAt, instantOf, shortDate, todayIn } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';

export class NoteRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'NoteRefused';
  }
}

export type NoteFlow = {
  menu: {
    select(options: readonly SelectOption[], opts?: { prompt?: string; initial?: string; confirms?: boolean; multiple?: boolean; note?: string }): Promise<string | readonly string[]>;
    input(prompt: string, opts?: { initial?: string }): Promise<string>;
    wait<T>(read: Promise<T>): Promise<T>;
  };
  readNotes(): Promise<ChartNotePayload[]>;
  post(command: CoreCommandPayload): Promise<void>;
  appointmentId: string | null;
  teeth: readonly string[];
  patientName: string;
  providerName: string;
  today: string;
  timeZone: string;
  canSign: boolean;
  initialSections?: Readonly<Record<string, string>>;
  onDraftChange?: (sections: Readonly<Record<string, string>>, body: string) => void;
};

type Section = { letter: string; prompt: string };

export const SECTIONS: readonly Section[] = [
  { letter: 'S', prompt: 'Subjective' },
  { letter: 'O', prompt: 'Objective' },
  { letter: 'A', prompt: 'Assessment' },
  { letter: 'P', prompt: 'Plan' },
];

export const PROMPT_REASON = 'Reason';
export const PROMPT_SAVE = 'Save note';
export const PROMPT_SAVE_CORRECTION = 'Save correction';
export const PROMPT_SIGN = 'Sign note';
export const PROMPT_SIGN_CORRECTED = 'Sign corrected note';
export const PROMPT_PICK_TO_SIGN = 'Note to sign';
export const PROMPT_PICK_TO_CORRECT = 'Note to correct';
export const NEEDS_A_SECTION = 'Write at least one of Subjective, Objective, Assessment or Plan.';
export const NEEDS_A_REASON = 'A correction needs a reason.';
export const NOTHING_TO_SIGN = 'No note is waiting for a signature.';
export const NOTHING_TO_CORRECT = 'There is no note to correct.';

const CONFIRM = 'confirm';
const LABEL_LIMIT = 60;
const SECTION_LINE = /^([SOAP]): ?(.*)$/;

export function joinSections(values: Readonly<Record<string, string>>): string {
  return SECTIONS.flatMap(({ letter }) => {
    const text = (values[letter] ?? '').trim();
    return text === '' ? [] : [`${letter}: ${text}`];
  }).join('\n');
}

export function splitSections(body: string): Record<string, string> {
  const values: Record<string, string> = {};
  let open = 'S';
  for (const line of body.split('\n')) {
    const match = SECTION_LINE.exec(line);
    if (match !== null) {
      open = match[1];
      values[open] = match[2];
      continue;
    }
    const text = line.trim();
    if (text === '') continue;
    values[open] = values[open] === undefined ? text : `${values[open]} ${text}`;
  }
  return values;
}

function formatNoteInstant(timeZone: string, recordedAt: string): string {
  return `${shortDate(localDateOf(timeZone, recordedAt))}, ${clockAt(timeZone, recordedAt)}`;
}

export function noteOption(note: ChartNotePayload, index: number, timeZone = 'UTC'): SelectOption {
  const flat = note.body.replaceAll('\n', ' ');
  const text = flat.length > LABEL_LIMIT ? `${flat.slice(0, LABEL_LIMIT)}...` : flat;
  return {
    id: note.id,
    label: `${text} · ${note.author_name} · ${formatNoteInstant(timeZone, note.recorded_at)}`,
    key: String(index + 1),
    glyph: 'rows',
  };
}

export function localDateOf(timeZone: string, recordedAt: string): string {
  return todayIn(timeZone, instantOf(recordedAt));
}

export function unsignedFirstToday(
  notes: readonly ChartNotePayload[],
  today: string,
  timeZone: string,
): ChartNotePayload[] {
  const onToday = (note: ChartNotePayload) => (localDateOf(timeZone, note.recorded_at) === today ? 0 : 1);
  return notes
    .filter((note) => note.allowed_actions.includes('sign'))
    .sort((left, right) => onToday(left) - onToday(right) || right.recorded_at.localeCompare(left.recorded_at));
}

export async function ask(flow: { menu: Pick<NoteFlow['menu'], 'select' | 'input'> }, options: readonly SelectOption[], prompt: string): Promise<string> {
  const picked = await flow.menu.select(options, { prompt });
  if (typeof picked !== 'string') throw new MenuCancel();
  return picked;
}

export async function confirm(flow: { menu: Pick<NoteFlow['menu'], 'select' | 'input'> }, prompt: string, sentence: string): Promise<void> {
  const picked = await flow.menu.select([{ id: CONFIRM, label: sentence, key: 'y', glyph: 'check' }], { prompt, confirms: true });
  if (typeof picked !== 'string') throw new MenuCancel();
}

async function askSections(flow: NoteFlow, initial: Readonly<Record<string, string>>): Promise<string> {
  const values: Record<string, string> = { ...initial };
  for (const { letter, prompt } of SECTIONS) {
    values[letter] = await flow.menu.input(prompt, { initial: values[letter] ?? '' });
    flow.onDraftChange?.({ ...values }, joinSections(values));
  }
  const body = joinSections(values);
  if (body === '') throw new NoteRefused(NEEDS_A_SECTION);
  return body;
}

function saveSentence(flow: NoteFlow, noun: string, providerName: string): string {
  const who = providerName === '' ? flow.patientName : `${flow.patientName}, ${providerName}`;
  return `Save ${noun} for ${who}?`;
}

function signSentence(note: ChartNotePayload, timeZone: string): string {
  return `Sign the note by ${note.author_name} from ${formatNoteInstant(timeZone, note.recorded_at)}?`;
}

export async function runWrite(flow: NoteFlow): Promise<void> {
  const body = await askSections(flow, flow.initialSections ?? {});
  await confirm(flow, PROMPT_SAVE, saveSentence(flow, 'note', flow.providerName));
  const command: CoreCommandPayload = { command: 'add_note_revision', body, teeth: [...flow.teeth] };
  if (flow.appointmentId !== null) command.appointment_id = flow.appointmentId;
  await flow.post(command);
}

async function pick(
  flow: NoteFlow,
  notes: readonly ChartNotePayload[],
  prompt: string,
  empty: string,
): Promise<ChartNotePayload> {
  if (notes.length === 0) throw new NoteRefused(empty);
  const chosen = await ask(flow, notes.map((note, index) => noteOption(note, index, flow.timeZone)), prompt);
  const note = notes.find((item) => item.id === chosen);
  if (note === undefined) throw new MenuCancel();
  return note;
}

async function signNote(flow: NoteFlow, note: ChartNotePayload, prompt: string): Promise<void> {
  await confirm(flow, prompt, signSentence(note, flow.timeZone));
  await flow.post({ command: 'sign_note', note_id: note.id, revision_hash: note.revision_hash });
}

export async function runSign(flow: NoteFlow): Promise<void> {
  const notes = unsignedFirstToday(await flow.menu.wait(flow.readNotes()), flow.today, flow.timeZone);
  const note = await pick(flow, notes, PROMPT_PICK_TO_SIGN, NOTHING_TO_SIGN);
  await signNote(flow, note, PROMPT_SIGN);
}

async function offerSign(flow: NoteFlow, noteId: string): Promise<void> {
  const note = (await flow.menu.wait(flow.readNotes())).find((item) => item.id === noteId);
  if (note === undefined || !note.allowed_actions.includes('sign')) return;
  try {
    await signNote(flow, note, PROMPT_SIGN_CORRECTED);
  } catch (error) {
    if (!(error instanceof MenuCancel)) throw error;
  }
}

export async function runCorrect(flow: NoteFlow): Promise<void> {
  const notes = (await flow.menu.wait(flow.readNotes())).filter((note) => note.allowed_actions.includes('correct'));
  const note = await pick(flow, notes, PROMPT_PICK_TO_CORRECT, NOTHING_TO_CORRECT);
  const reason = (await flow.menu.input(PROMPT_REASON)).trim();
  if (reason === '') throw new NoteRefused(NEEDS_A_REASON);
  const body = await askSections(flow, splitSections(note.body));
  await confirm(flow, PROMPT_SAVE_CORRECTION, saveSentence(flow, 'correction', note.provider_name ?? ''));
  const command: CoreCommandPayload = {
    command: 'add_note_revision',
    note_id: note.id,
    body,
    teeth: note.teeth,
    reason,
  };
  if (note.appointment_id !== null) command.appointment_id = note.appointment_id;
  await flow.post(command);
  if (flow.canSign) await offerSign(flow, note.id);
}
