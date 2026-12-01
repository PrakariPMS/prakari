import type { DocumentPayload } from '../api/types.ts';
import { recallDay } from './banner.ts';
import { documentUrl, RADIOGRAPH_NOTICE } from './toothCard.ts';

const RADIOGRAPH = 'radiograph';
const INLINE_IMAGE_TYPES: ReadonlySet<string> = new Set([
  'image/jpeg',
  'image/png',
  'image/gif',
  'image/webp',
]);

const KIND_LABELS: Readonly<Record<string, string>> = {
  radiograph: 'Radiograph',
  photo: 'Photo',
  scan: 'Scan',
  form: 'Form',
  perio_chart: 'Perio chart',
  narrative: 'Narrative',
  cbct: 'CBCT',
  other: 'Other',
};

export type ToothImageItem = {
  id: string;
  kind: string;
  kindLabel: string;
  dateKey: string;
  dateLabel: string;
  providerName: string | null;
  teeth: readonly string[];
  caption: string;
  url: string;
  showsInline: boolean;
  radiograph: boolean;
};

export { RADIOGRAPH_NOTICE };

function effectiveDateKey(document: DocumentPayload): string {
  if (document.acquired_on !== null && document.acquired_on !== '') {
    return document.acquired_on;
  }
  return document.registered_at.slice(0, 10);
}

function compareMostRecent(left: DocumentPayload, right: DocumentPayload): number {
  const dateDiff = effectiveDateKey(right).localeCompare(effectiveDateKey(left));
  if (dateDiff !== 0) return dateDiff;
  const regDiff = right.registered_at.localeCompare(left.registered_at);
  if (regDiff !== 0) return regDiff;
  return left.id.localeCompare(right.id);
}

export function kindLabelFor(kind: string): string {
  return KIND_LABELS[kind] ?? kind;
}

export function imagesForTeeth(
  documents: readonly DocumentPayload[],
  selectedTeeth: readonly string[],
  today: string,
): ToothImageItem[] {
  if (selectedTeeth.length === 0) return [];
  const wanted = new Set(selectedTeeth);
  return documents
    .filter((doc) => doc.status !== 'entered_in_error' && doc.teeth.some((tooth) => wanted.has(tooth)))
    .sort(compareMostRecent)
    .map((doc) => {
      const kindLabel = kindLabelFor(doc.kind);
      const dateKey = effectiveDateKey(doc);
      const dateLabel = dateKey !== '' ? recallDay(dateKey, today) : '';
      const caption = [kindLabel, dateLabel, doc.provider_name ?? '']
        .filter((part) => part !== '')
        .join(' · ');
      return {
        id: doc.id,
        kind: doc.kind,
        kindLabel,
        dateKey,
        dateLabel,
        providerName: doc.provider_name,
        teeth: doc.teeth,
        caption,
        url: documentUrl(doc.id),
        showsInline: INLINE_IMAGE_TYPES.has(doc.media_type),
        radiograph: doc.kind === RADIOGRAPH,
      };
    });
}
