import type { AppointmentPayload } from './api/types.ts';
import { displayName } from './time.ts';

export type PositionedCard = {
  id: string;
  top: number;
  height: number;
};

export function matchingAppointmentIds(
  cards: readonly AppointmentPayload[],
  query: string,
  privacy: boolean,
): string[] {
  const needle = query.trim().toLowerCase();
  if (needle === '') return [];
  return [...cards]
    .filter((card) => displayName(card.patient_name, privacy).toLowerCase().includes(needle))
    .sort((a, b) => a.starts_local.localeCompare(b.starts_local) || a.appointment_id.localeCompare(b.appointment_id))
    .map((card) => card.appointment_id);
}

export function isNameFilterChar(
  event: {
    key: string;
    ctrlKey?: boolean;
    metaKey?: boolean;
    altKey?: boolean;
    isComposing?: boolean;
  },
  active: boolean,
): boolean {
  if (event.ctrlKey === true || event.metaKey === true || event.altKey === true || event.isComposing === true) {
    return false;
  }
  if (active) return /^[a-zA-Z '\-]$/.test(event.key);
  return /^[a-zA-Z]$/.test(event.key);
}

export function digitKeyIndex(event: {
  key: string;
  shiftKey?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  isComposing?: boolean;
}): number | null {
  if (
    event.shiftKey === true ||
    event.ctrlKey === true ||
    event.metaKey === true ||
    event.altKey === true ||
    event.isComposing === true
  ) {
    return null;
  }
  if (!/^[1-9]$/.test(event.key)) return null;
  return Number(event.key) - 1;
}

export function visibleColumnCards(
  cards: readonly PositionedCard[],
  scrollTop: number,
  viewportHeight: number,
  headHeight: number,
): string[] {
  const visibleBottom = scrollTop + Math.max(viewportHeight - headHeight, 0);
  return [...cards]
    .filter((card) => card.top + card.height > scrollTop && card.top < visibleBottom)
    .sort((a, b) => a.top - b.top || a.id.localeCompare(b.id))
    .map((card) => card.id);
}

export function stepColumnIndex(current: number, columnCount: number, direction: 1 | -1): number {
  if (columnCount <= 0) return 0;
  return (current + direction + columnCount) % columnCount;
}
