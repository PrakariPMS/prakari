import type { PerioExamPayload, PerioExamSummaryPayload } from '../api/types';
import { shortDate } from '../time.ts';
import { recallDay } from './banner.ts';

export function finishedBadge(exam: PerioExamSummaryPayload | undefined): string {
  if (exam?.status !== 'finished') return '';
  return exam.coverage === 'partial' ? 'Finished · incomplete' : 'Finished';
}

export function carriedFromLabel(exam: Pick<PerioExamPayload, 'exam_on' | 'carried_from'> | null): string | null {
  if (exam === null || exam.carried_from === null) return null;
  return recallDay(exam.carried_from.exam_on, exam.exam_on);
}

export function examBadges(
  summary: PerioExamSummaryPayload | undefined,
  carriedFrom: string | null,
  boneLossPct: number | null = null,
): string {
  const carried = carriedFrom === null ? '' : `carried from ${carriedFrom}`;
  const boneLoss = boneLossPct === null ? '' : `bone loss ${boneLossPct}%`;
  return [finishedBadge(summary), carried, boneLoss].filter((badge) => badge !== '').join(' · ');
}

export function carrySource(exams: readonly PerioExamSummaryPayload[]): PerioExamSummaryPayload | undefined {
  return exams.find((exam) => exam.carry_source);
}

export function describeExam(exam: PerioExamSummaryPayload): string {
  const counts = `${exam.sites_assessed}/${exam.sites_eligible} sites assessed`;
  if (exam.status === 'finished') return `${shortDate(exam.exam_on)} · ${finishedBadge(exam)} · ${counts}`;
  const state = exam.status === 'recorded' ? '' : ' · entered in error';
  const incomplete = exam.coverage === 'partial' ? ' · incomplete' : '';
  return `${shortDate(exam.exam_on)} · ${counts}${incomplete}${state}`;
}

export function newExamLabel(date: string): string {
  return `New exam ${shortDate(date)}`;
}

export function examHeading(examOn: string | null, newExamDate: string, badge = ''): string {
  if (examOn === null) return newExamLabel(newExamDate);
  return badge === '' ? `Exam ${shortDate(examOn)}` : `Exam ${shortDate(examOn)} · ${badge}`;
}

export function defaultExam(exams: readonly PerioExamSummaryPayload[], today: string | null): PerioExamSummaryPayload | undefined {
  return exams.find((exam) => exam.takes_readings || (exam.status === 'finished' && exam.exam_on === today));
}

export function splitExams(exams: PerioExamSummaryPayload[], showErrors: boolean): { visible: PerioExamSummaryPayload[]; errorCount: number } {
  return {
    visible: exams.filter((exam) => exam.status !== 'entered_in_error' || showErrors),
    errorCount: exams.filter((exam) => exam.status === 'entered_in_error').length,
  };
}
