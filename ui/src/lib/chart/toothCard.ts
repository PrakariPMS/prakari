import type { DocumentPayload } from '../api/types.ts';
import { documentKindLabel } from '../labels.ts';
import { recallDay } from './banner.ts';

export const RADIOGRAPH_NOTICE = 'Reference only. Not for diagnostic use.';
export const OPEN_FILE_LABEL = 'Open file';
export const IMAGES_TITLE = 'Images';
export const IMAGES_FAILED = 'Images could not be read.';
export const ONE_TOOTH_FOR_CARD = 'Select one tooth to open its card.';
export const NOTHING_FOR_TOOTH = 'Nothing is recorded for this tooth.';

const RADIOGRAPH = 'radiograph';
const DIGIT_KEYS = 9;
const INLINE_IMAGE_TYPES: ReadonlySet<string> = new Set(['image/jpeg', 'image/png', 'image/gif', 'image/webp']);

export type ImageRow = {
  id: string;
  text: string;
  kind: string;
  url: string;
  showsInline: boolean;
  radiograph: boolean;
};

export function documentUrl(id: string): string {
  return `/api/documents/${encodeURIComponent(id)}/file`;
}

export function toothImageRows(documents: readonly DocumentPayload[], tooth: string, today: string): ImageRow[] {
  return documents
    .filter((document) => document.teeth.includes(tooth))
    .map((document) => ({
      id: document.id,
      text: [
        documentKindLabel(document.kind),
        document.acquired_on === null ? '' : recallDay(document.acquired_on, today),
        document.provider_name ?? '',
      ]
        .filter((part) => part !== '')
        .join(' · '),
      kind: document.kind,
      url: documentUrl(document.id),
      showsInline: INLINE_IMAGE_TYPES.has(document.media_type),
      radiograph: document.kind === RADIOGRAPH,
    }));
}

export function stepRow(index: number, count: number, delta: number): number {
  return count === 0 ? 0 : (index + delta + count) % count;
}

export function digitRow(key: string, count: number): number | null {
  if (!/^[1-9]$/.test(key)) return null;
  const row = Number(key) - 1;
  return row < Math.min(count, DIGIT_KEYS) ? row : null;
}
