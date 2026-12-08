import type { CoreCommandPayload, PerioEntryPayload, PerioExamPayload } from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { confirm, NEEDS_A_REASON, NoteRefused, type NoteFlow } from './notes.ts';

export type PerioSiteRef = { tooth: number; site: string };

export type PerioCorrectFlow = {
  menu: NoteFlow['menu'];
  exam(): PerioExamPayload | null;
  selected(): readonly PerioSiteRef[];
  entriesOf(line: string): { entries: PerioEntryPayload[] } | { error: string };
  today(): string;
  post(command: CoreCommandPayload, notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_VALUES = 'Corrected values';
export const PROMPT_REASON = 'Reason';
export const PROMPT_REVISE_CONFIRM = 'Revise perio values';
export const PROMPT_EXAM_CONFIRM = 'Exam entered in error';
export const NO_PERIO_EXAM_TO_REVISE = 'No perio exam to revise.';
export const NO_PERIO_EXAM_TO_MARK = 'No perio exam to mark.';
export const SELECT_PERIO_SITES = 'Select the perio sites to revise.';
export const NEEDS_CORRECTED_VALUES = 'Type the corrected values, for example 5 or 4 bop.';

const SITE_WORDS: Record<string, string> = { B: 'bm', L: 'lm' };

export function siteWord(site: string): string {
  return SITE_WORDS[site] ?? site.toLowerCase();
}

export function reviseLines(sites: readonly PerioSiteRef[], values: string): string[] {
  const byTooth = new Map<number, string[]>();
  for (const { tooth, site } of sites) byTooth.set(tooth, [...(byTooth.get(tooth) ?? []), siteWord(site)]);
  return [...byTooth.entries()]
    .sort(([left], [right]) => left - right)
    .map(([tooth, words]) => `${tooth} ${words.join(' ')} ${values}`);
}

export function sitesLabel(sites: readonly PerioSiteRef[]): string {
  return sites.map(({ tooth, site }) => `#${tooth} ${site}`).join(', ');
}

async function reasonFor(flow: PerioCorrectFlow): Promise<string> {
  const reason = (await flow.menu.input(PROMPT_REASON)).trim();
  if (reason === '') throw new NoteRefused(NEEDS_A_REASON);
  return reason;
}

export async function runRevisePerio(flow: PerioCorrectFlow): Promise<void> {
  const exam = flow.exam();
  if (exam === null) throw new NoteRefused(NO_PERIO_EXAM_TO_REVISE);
  const sites = flow.selected();
  if (sites.length === 0) throw new NoteRefused(SELECT_PERIO_SITES);
  const values = (await flow.menu.input(PROMPT_VALUES)).trim();
  if (values === '') throw new NoteRefused(NEEDS_CORRECTED_VALUES);
  const entries: PerioEntryPayload[] = [];
  for (const line of reviseLines(sites, values)) {
    const built = flow.entriesOf(line);
    if ('error' in built) throw new NoteRefused(built.error);
    entries.push(...built.entries);
  }
  const reason = await reasonFor(flow);
  const day = recallDay(exam.exam_on, flow.today());
  await confirm(
    flow,
    PROMPT_REVISE_CONFIRM,
    `Revise ${sitesLabel(sites)} to ${values} on ${flow.patientName}'s ${day} exam?`,
  );
  await flow.post(
    { command: 'revise_perio_exam', exam_id: exam.id, entries, reason },
    `Revised ${flow.patientName}: ${sitesLabel(sites)} to ${values}`,
  );
}

export async function runPerioExamError(flow: PerioCorrectFlow): Promise<void> {
  const exam = flow.exam();
  if (exam === null) throw new NoteRefused(NO_PERIO_EXAM_TO_MARK);
  if (!exam.allowed_actions.includes('entered_in_error')) {
    throw new NoteRefused(exam.enter_in_error_refusal ?? 'This perio exam cannot be marked entered in error.');
  }
  const reason = await reasonFor(flow);
  const day = recallDay(exam.exam_on, flow.today());
  await confirm(flow, PROMPT_EXAM_CONFIRM, `Mark ${flow.patientName}'s ${day} exam entered in error?`);
  await flow.post(
    { command: 'enter_in_error', stream: { perio_exam: exam.id }, reason },
    `Marked ${flow.patientName}'s ${day} exam entered in error`,
  );
}
