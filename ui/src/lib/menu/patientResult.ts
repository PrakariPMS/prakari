import { displayName } from '../time.ts';

export const NO_UPCOMING_VISIT = 'No upcoming visit';

export type PatientResultInput = {
  name: string;
  chartNumber: string | null;
  nextVisitDate: string | null;
  nextVisitWithheld: boolean;
  privacy: boolean;
};

export type PatientResultText = {
  label: string;
  detail: string;
};

export function formatPatientResult(input: PatientResultInput): PatientResultText {
  const chart = input.chartNumber ?? '';
  const visit = input.nextVisitWithheld ? '' : (input.nextVisitDate ?? NO_UPCOMING_VISIT);
  const detail = [chart, visit].filter((part) => part !== '').join(' · ');
  return { label: displayName(input.name, input.privacy), detail };
}
