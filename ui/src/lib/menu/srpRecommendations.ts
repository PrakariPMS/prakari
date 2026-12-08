import type {
  PerioExamPayload,
  PerioQuadrant,
  SrpDecisionKind,
  SrpQuadrantRecommendationPayload,
} from '../api/types.ts';
import { recallDay } from '../chart/banner.ts';
import { needsPermission } from '../labels.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export type SrpRecommendationFlow = {
  menu: NoteFlow['menu'];
  exam(): Promise<PerioExamPayload | null>;
  permissions(): readonly string[];
  today(): string;
  patientName: string;
  decide(
    examId: string,
    quadrant: PerioQuadrant,
    decision: SrpDecisionKind,
    overrideReason: string | null,
    notice: string,
  ): Promise<void>;
};

export const NO_PERIO_EXAM = 'No perio exam.';
export const EXAM_NOT_FINISHED = 'Finish the perio exam to view SRP recommendations.';
export const NO_SRP_RECOMMENDATIONS = 'No quadrants meet the D4341 SRP recommendation threshold.';
export const OVERRIDE_REASON_REQUIRED = 'Enter a reason to override the SRP recommendation.';
export const PROMPT_SRP_ACTION = 'SRP recommendation action';
export const PROMPT_OVERRIDE_REASON = 'Override reason';

const PLAN_WRITE = 'plan.write';

function recommendationStatus(row: SrpQuadrantRecommendationPayload): string {
  if (row.decision === null) return 'Proposed';
  if (row.decision.decision === 'accepted') return 'Accepted';
  return `Overridden: ${row.decision.override_reason ?? ''}`.trim();
}

function teethText(teeth: readonly number[]): string {
  return teeth.map((tooth) => `#${tooth}`).join(', ');
}

export function srpRecommendationTitle(patientName: string, examOn: string, today: string): string {
  return `SRP recommendations · ${patientName} · ${recallDay(examOn, today)} exam`;
}

export function srpRecommendationRows(
  recommendations: readonly SrpQuadrantRecommendationPayload[],
  held: readonly string[],
): SelectOption[] {
  const canDecide = held.includes(PLAN_WRITE);
  return recommendations.map((row, index): SelectOption => {
    const baseLabel = `${row.quadrant} · ${row.code} · ${row.qualifying_tooth_count} teeth (${teethText(row.qualifying_teeth)})`;
    const label = row.decision === null ? `${baseLabel} · ${recommendationStatus(row)}` : baseLabel;
    const disabled =
      row.decision !== null
        ? recommendationStatus(row)
        : !canDecide
          ? needsPermission(PLAN_WRITE)
          : undefined;
    return {
      id: row.quadrant,
      key: String(index + 1),
      label,
      glyph: 'rows',
      ...(disabled === undefined ? {} : { disabled }),
    };
  });
}

export async function runSrpRecommendations(flow: SrpRecommendationFlow): Promise<void> {
  const exam = await flow.menu.wait(flow.exam());
  if (exam === null) throw new NoteRefused(NO_PERIO_EXAM);
  if (exam.finished_at === null) throw new NoteRefused(EXAM_NOT_FINISHED);
  if (exam.srp_recommendations.length === 0) throw new NoteRefused(NO_SRP_RECOMMENDATIONS);
  const title = srpRecommendationTitle(flow.patientName, exam.exam_on, flow.today());
  const options = srpRecommendationRows(exam.srp_recommendations, flow.permissions());
  const picked = await ask(flow, options, title);
  const chosen = exam.srp_recommendations.find((row) => row.quadrant === picked);
  if (chosen === undefined) throw new MenuCancel();
  const action = await ask(
    flow,
    [
      { id: 'accepted', key: 'a', label: `Accept ${chosen.code} (${chosen.quadrant})`, glyph: 'check' },
      { id: 'overridden', key: 'o', label: `Override ${chosen.code} (${chosen.quadrant}) with reason`, glyph: 'rows' },
    ],
    `${chosen.quadrant} · ${chosen.code} · ${PROMPT_SRP_ACTION}`,
  );
  if (action === 'accepted') {
    await confirm(
      flow,
      'Add SRP to treatment plan',
      `Add ${chosen.code} (${chosen.quadrant}) to the treatment plan?`,
    );
    await flow.decide(
      exam.id,
      chosen.quadrant,
      'accepted',
      null,
      `Added ${chosen.code} (${chosen.quadrant}) to treatment plan`,
    );
    return;
  }
  const reason = (await flow.menu.input(PROMPT_OVERRIDE_REASON)).trim();
  if (reason === '') throw new NoteRefused(OVERRIDE_REASON_REQUIRED);
  await confirm(
    flow,
    `Override ${chosen.code} (${chosen.quadrant})`,
    `Override ${chosen.code} (${chosen.quadrant}): ${reason}?`,
  );
  await flow.decide(
    exam.id,
    chosen.quadrant,
    'overridden',
    reason,
    `Overrode ${chosen.code} (${chosen.quadrant}) recommendation`,
  );
}
