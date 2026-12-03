import type { PeopleMatchPayload } from '../api/types.ts';
import { formatPatientResult } from './patientResult.ts';
import type { CurrentPatient, Provider, ProviderItem } from './model.ts';
import { providerRowIds } from './model.ts';
import { peopleSearchRows } from './provider.ts';

export type PeopleSearch = {
  provider: Provider;
  found(rowId: string): CurrentPatient | null;
};

export function createPeopleSearch(search: (query: string) => Promise<PeopleMatchPayload[]>): PeopleSearch {
  const byRow = new Map<string, PeopleMatchPayload>();

  function items(people: readonly PeopleMatchPayload[], privacy: boolean): ProviderItem[] {
    const ids = providerRowIds(
      'find',
      people.map((person) => person.patient_id),
    );
    const listed: ProviderItem[] = [];
    for (let index = 0; index < people.length; index += 1) {
      const person = people[index];
      const id = ids[index];
      if (person === undefined || id === undefined) continue;
      byRow.set(id, person);
      const text = formatPatientResult({
        name: person.display_name,
        chartNumber: person.chart_number,
        nextVisitDate: person.next_visit?.date ?? null,
        nextVisitWithheld: person.next_visit_withheld,
        privacy,
      });
      listed.push({
        value: person.patient_id,
        label: text.label,
        description: text.detail,
        glyph: 'user',
        matchLabel: person.display_name,
      });
    }
    return listed;
  }

  const provider: Provider = (ctx, query) =>
    peopleSearchRows(query, search).then((people) => items(people, ctx.privacy === true));
  provider.keystroke = true;

  function found(rowId: string): CurrentPatient | null {
    const person = byRow.get(rowId);
    if (person === undefined) return null;
    const visit = person.next_visit;
    return {
      patientId: person.patient_id,
      chartId: person.chart_id,
      name: person.display_name,
      birthDate: person.birth_date,
      chartNumber: person.chart_number,
      nextVisit:
        visit === null
          ? null
          : { appointmentId: visit.appointment_id, officeId: visit.office_id, date: visit.date },
    };
  }

  return { provider, found };
}
