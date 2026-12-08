import type { CoreCommandPayload, PerioExamPayload, PerioExamSummaryPayload } from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { confirm, NoteRefused, type NoteFlow } from './notes.ts';

export type PerioFinishFlow = {
  menu: NoteFlow['menu'];
  exam(): PerioExamPayload | null;
  exams(): readonly PerioExamSummaryPayload[];
  today(): string;
  post(command: CoreCommandPayload, notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_FINISH_CONFIRM = 'Finish exam';
export const NO_PERIO_EXAM_TO_FINISH = 'No perio exam to finish.';
const MARKED_INCOMPLETE = ' It will be marked incomplete.';

export async function runFinishPerio(flow: PerioFinishFlow): Promise<void> {
  const exam = flow.exam();
  if (exam === null) throw new NoteRefused(NO_PERIO_EXAM_TO_FINISH);
  if (!exam.allowed_actions.includes('finished')) {
    throw new NoteRefused(exam.finish_refusal ?? 'This perio exam cannot be finished.');
  }
  const counts = flow.exams().find((row) => row.id === exam.id);
  if (counts === undefined) throw new NoteRefused(NO_PERIO_EXAM_TO_FINISH);
  const incomplete = counts.coverage === 'partial';
  const day = recallDay(exam.exam_on, flow.today());
  await confirm(
    flow,
    PROMPT_FINISH_CONFIRM,
    `Finish ${flow.patientName}'s ${day} exam? ${counts.sites_assessed} of ${counts.sites_eligible} sites assessed.${incomplete ? MARKED_INCOMPLETE : ''}`,
  );
  await flow.post(
    { command: 'finish_perio_exam', exam_id: exam.id, acknowledge_incomplete: incomplete },
    `Finished ${flow.patientName}'s ${day} exam${incomplete ? ' as incomplete' : ''}`,
  );
}
