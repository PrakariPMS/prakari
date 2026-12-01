export const ENTRY_DATE_REFUSAL = 'Enter the entry date as YYYY-MM-DD.';

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;

export function entryDateOf(text: string): string | null {
  const trimmed = text.trim();
  const match = ISO_DATE.exec(trimmed);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  const calendar = new Date(Date.UTC(year, month - 1, day));
  if (calendar.getUTCFullYear() !== year || calendar.getUTCMonth() !== month - 1 || calendar.getUTCDate() !== day) {
    return null;
  }
  return trimmed;
}
