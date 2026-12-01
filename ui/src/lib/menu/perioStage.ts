import type { CoreCommandPayload, PerioGradePayload, SummaryPerioExamPayload } from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { romanStage } from '../chart/perioSummary.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class PerioStageRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PerioStageRefused';
  }
}

export type PerioStageFlow = {
  menu: NoteFlow['menu'];
  exams(): readonly SummaryPerioExamPayload[];
  today(): string;
  post(command: CoreCommandPayload, notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_STAGE = 'Stage';
export const PROMPT_GRADE = 'Grade';
export const PROMPT_STAGE_CONFIRM = 'Stage and grade';
export const NO_PERIO_EXAM_TO_STAGE = 'No perio exam to stage.';

const STAGES = [1, 2, 3, 4];
const GRADES: readonly PerioGradePayload[] = ['A', 'B', 'C'];

const stageOptions: SelectOption[] = STAGES.map((stage) => ({
  id: String(stage),
  label: `Stage ${romanStage(stage)}`,
  key: String(stage),
  glyph: 'rows',
}));

const gradeOptions: SelectOption[] = GRADES.map((grade) => ({
  id: grade,
  label: `Grade ${grade}`,
  key: grade.toLowerCase(),
  glyph: 'rows',
}));

export async function runStagePerio(flow: PerioStageFlow): Promise<void> {
  const latest = flow.exams()[0];
  if (latest === undefined) throw new PerioStageRefused(NO_PERIO_EXAM_TO_STAGE);
  const stage = Number(await ask(flow, stageOptions, PROMPT_STAGE));
  const grade = (await ask(flow, gradeOptions, PROMPT_GRADE)) as PerioGradePayload;
  const staged = `stage ${romanStage(stage)} grade ${grade}`;
  const day = recallDay(latest.exam_on, flow.today());
  await confirm(
    flow,
    PROMPT_STAGE_CONFIRM,
    `Stage ${romanStage(stage)} grade ${grade} periodontitis on ${flow.patientName}'s ${day} exam?`,
  );
  await flow.post(
    { command: 'stage_perio_exam', exam_id: latest.id, stage, grade },
    `Staged ${flow.patientName}: ${staged}`,
  );
}
