import { initials } from './time.ts';

export type ChairClinician = {
  providerId: string;
  initials: string;
  role: 'hygienist' | 'dentist';
};

const ROLE_ORDER: Record<ChairClinician['role'], number> = { hygienist: 0, dentist: 1 };

export function cliniciansInChair(
  cards: readonly { provider_segments: readonly { provider_id: string; provider_name: string; role: string }[] }[],
): ChairClinician[] {
  const people = new Map<string, ChairClinician & { name: string }>();
  for (const card of cards) {
    for (const segment of card.provider_segments) {
      if (segment.role !== 'hygienist' && segment.role !== 'dentist') continue;
      if (people.has(segment.provider_id)) continue;
      people.set(segment.provider_id, {
        providerId: segment.provider_id,
        initials: initials(segment.provider_name),
        role: segment.role,
        name: segment.provider_name,
      });
    }
  }
  return [...people.values()]
    .sort((left, right) => ROLE_ORDER[left.role] - ROLE_ORDER[right.role] || left.name.localeCompare(right.name) || left.providerId.localeCompare(right.providerId))
    .map((person) => ({ providerId: person.providerId, initials: person.initials, role: person.role }));
}

export function operatoryNumber(index: number): string {
  return String(index + 1).padStart(2, '0');
}
