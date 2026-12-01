import type { CoreCommandPayload, PerioExamSummaryPayload } from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { carrySource } from '../chart/examLabel.ts';
import { confirm, NoteRefused, type NoteFlow } from './notes.ts';

export type PerioCarryFlow = {
  menu: NoteFlow['menu'];
  chartId: string;
  exams(): readonly PerioExamSummaryPayload[];
  today(): string;
  post(command: CarryForwardCommand, notice: string): void;
};

export type CarryForwardCommand = Extract<CoreCommandPayload, { command: 'carry_forward_perio_exam' }>;

export const PROMPT_CARRY_CONFIRM = 'Carry forward';
export const NO_EARLIER_EXAM_TO_CARRY = 'No earlier exam to carry forward.';

export async function runCarryForwardPerio(flow: PerioCarryFlow): Promise<void> {
  const source = carrySource(flow.exams());
  if (source === undefined) throw new NoteRefused(NO_EARLIER_EXAM_TO_CARRY);
  const today = flow.today();
  const day = recallDay(source.exam_on, today);
  await confirm(
    flow,
    PROMPT_CARRY_CONFIRM,
    `Start today's exam from the ${day} exam? Depth, bleeding and recession are copied as carried values until remeasured.`,
  );
  flow.post(
    {
      command: 'carry_forward_perio_exam',
      input: { chart_id: flow.chartId, exam_on: today, from_exam_id: source.id },
    },
    `Carried forward the ${day} exam`,
  );
}
