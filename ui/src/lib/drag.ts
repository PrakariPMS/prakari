import type { Span } from './layout';
import type { VisitPlacement } from './menu/booking';

export const SLOT_MINUTES = 10;

export type GridGeometry = {
  width: number;
  columns: number;
  columnWeights?: readonly number[];
  range: Span;
  pixelsPerMinute: number;
};

export type Pointer = {
  x: number;
  y: number;
  grabMinutes: number;
};

export type DropTarget = {
  column: number;
  from: number;
};

export function columnIndexAt(x: number, width: number, weights: readonly number[]): number {
  if (weights.length <= 1 || width <= 0) return 0;
  const total = weights.reduce((sum, weight) => sum + weight, 0);
  if (total <= 0) return 0;
  const clamped = clamp(x / width, 0, 1);
  let boundary = 0;
  for (let index = 0; index < weights.length; index += 1) {
    boundary += weights[index] / total;
    if (clamped < boundary) return index;
  }
  return weights.length - 1;
}

export function dropTarget(
  geometry: GridGeometry,
  pointer: Pointer,
  duration: number,
  crossesMidnight = false,
): DropTarget {
  const column =
    geometry.columnWeights !== undefined && geometry.columnWeights.length === geometry.columns
      ? columnIndexAt(pointer.x, geometry.width, geometry.columnWeights)
      : clamp(
          Math.floor(pointer.x / (geometry.width / Math.max(geometry.columns, 1))),
          0,
          Math.max(geometry.columns - 1, 0),
        );
  const raw = geometry.range.from + pointer.y / geometry.pixelsPerMinute - pointer.grabMinutes;
  const snapped = Math.round(raw / SLOT_MINUTES) * SLOT_MINUTES;
  const room = crossesMidnight ? SLOT_MINUTES : duration;
  const latest = Math.max(
    Math.floor((geometry.range.to - room) / SLOT_MINUTES) * SLOT_MINUTES,
    geometry.range.from,
  );
  return { column, from: clamp(snapped, geometry.range.from, latest) };
}

export function localAt(date: string, minutes: number): string {
  const hours = String(Math.floor(minutes / 60)).padStart(2, '0');
  const rest = String(minutes % 60).padStart(2, '0');
  return `${date}T${hours}:${rest}:00`;
}

export function sameTarget(left: DropTarget, right: DropTarget): boolean {
  return left.column === right.column && left.from === right.from;
}

export type MoveRequest = {
  starts_local: string;
  minutes: number;
  operatory_id: string;
  provider_id: string;
  exam_dentist_id: string | null;
};

export function moveRequest(
  visit: VisitPlacement,
  startsLocal: string,
  operatoryId: string,
): MoveRequest {
  return {
    starts_local: startsLocal,
    minutes: visit.minutes,
    operatory_id: operatoryId,
    provider_id: visit.providerId,
    exam_dentist_id: visit.examDentist === 'none' ? null : visit.examDentist,
  };
}

export const EDGE_BAND_PX = 48;

export const EDGE_MAX_SPEED_PX = 12;

export function edgeScrollStep(pointer: number, low: number, high: number): number {
  const lowMagnitude = bandMagnitude(low + EDGE_BAND_PX - pointer);
  const highMagnitude = bandMagnitude(pointer - (high - EDGE_BAND_PX));
  if (lowMagnitude === highMagnitude) return 0;
  return lowMagnitude > highMagnitude ? -lowMagnitude : highMagnitude;
}

function bandMagnitude(depth: number): number {
  if (depth <= 0) return 0;
  return Math.min((EDGE_MAX_SPEED_PX * depth) / EDGE_BAND_PX, EDGE_MAX_SPEED_PX);
}

function clamp(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), high);
}

export function scrollRoom(step: number, position: number, maximum: number): number {
  const next = position + step;
  if (next > maximum) return maximum - position;
  if (next < 0) return 0 - position;
  return step;
}
