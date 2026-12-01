import { ApiError } from '../api/api.ts';
import type { BreakglassReviewPayload, OfficePayload } from '../api/types.ts';
import { failureText } from '../failureText.ts';
import { officeFor } from '../shellState.ts';
import { displayName, localDateTime } from '../time.ts';

export class ReviewsRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'ReviewsRefused';
  }
}

export type ReviewCounts = { pending: number; overdue: number };

export const NO_REVIEWS: ReviewCounts = { pending: 0, overdue: 0 };

export const REVIEW_PERMISSION = 'breakglass.review';
export const REVIEWS_TITLE = 'Break-glass reviews';
export const COUNTS_PLACEHOLDER = '{counts}';
export const ALREADY_REVIEWED = 'That use has already been reviewed.';
export const OWN_USE = 'You cannot review your own break-glass use. Another reviewer has to.';
export const NOT_THE_REVIEWER = 'Only the person who reviewed it can undo the review.';
export const REVIEW_NOT_TODAY = 'A review can be undone only on the day it was made. It stays reviewed.';
export const NOT_REVIEWED = 'That use is not reviewed, so there is nothing to undo.';
export const NOT_PERMITTED = 'You no longer have permission to review break-glass uses.';
export const USE_NOT_LISTED = 'That use is no longer listed.';
export const NOTHING_TO_REVIEW = 'There is no use to review.';
export const NOTHING_TO_UNDO = 'This card has not reviewed anything to undo.';
export const REVIEW_NOT_OFFERED = 'This use cannot be marked reviewed now.';
export const FLAG_NOT_OFFERED = 'This use cannot be flagged now.';
export const OFFICE_NOT_AVAILABLE = 'The current office is not available; choose an office on the day book.';
export const PROMPT_FLAG_NOTE = 'Note for the flag (optional)';
export const REVIEWS_NOT_REFRESHED = 'The list could not be refreshed.';

const SEPARATOR = ' · ';

const REFUSALS: Readonly<Record<string, string>> = {
  already_reviewed: ALREADY_REVIEWED,
  own_use: OWN_USE,
  not_the_reviewer: NOT_THE_REVIEWER,
  review_not_today: REVIEW_NOT_TODAY,
  not_reviewed: NOT_REVIEWED,
  forbidden: NOT_PERMITTED,
  not_found: USE_NOT_LISTED,
};

export type ReviewedHere = { useId: string; outcome: 'reviewed' | 'flagged'; summary: string; use: BreakglassReviewPayload };

export type ReviewsState = {
  reviews: BreakglassReviewPayload[];
  highlightedId: string | null;
  reviewedHere: ReviewedHere[];
};

export type ReviewChange = (state: ReviewsState) => ReviewsState;

export type ReviewRowView = {
  id: string;
  when: string;
  user: string;
  patient: string;
  reason: string;
  note: string;
  overdue: boolean;
  highlighted: boolean;
};

export type ReviewKeyResult = { route: string } | { refusal: string } | null;

export function reviewsSuffix(counts: ReviewCounts): string {
  if (counts.pending <= 0) return '';
  const overdue = counts.overdue > 0 ? `${SEPARATOR}${counts.overdue} overdue` : '';
  return ` ${counts.pending}${overdue}`;
}

export function reviewsLabel(counts: ReviewCounts): string {
  return `${REVIEWS_TITLE}${reviewsSuffix(counts)}`;
}

export function reviewsLine(counts: ReviewCounts): string | null {
  return counts.pending > 0 ? reviewsLabel(counts) : null;
}

export function reviewsLineFor(counts: ReviewCounts, permissions: readonly string[]): string | null {
  return permissions.includes(REVIEW_PERMISSION) ? reviewsLine(counts) : null;
}

export function reasonLabel(code: string): string {
  return code
    .split('_')
    .filter((word) => word !== '')
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(' ');
}

export function highlightedReview(reviews: readonly BreakglassReviewPayload[], id: string | null): BreakglassReviewPayload | null {
  return reviews.find((review) => review.id === id) ?? reviews[0] ?? null;
}

export function stepReviewHighlight(reviews: readonly BreakglassReviewPayload[], id: string | null, step: number): string | null {
  const current = highlightedReview(reviews, id);
  if (current === null) return null;
  const index = reviews.indexOf(current) + step;
  return reviews[Math.min(Math.max(index, 0), reviews.length - 1)].id;
}

export function highlightNear(
  before: readonly BreakglassReviewPayload[],
  after: readonly BreakglassReviewPayload[],
  id: string,
): string | null {
  if (after.some((review) => review.id === id)) return id;
  const index = before.findIndex((review) => review.id === id);
  if (after.length === 0) return null;
  return after[Math.min(Math.max(index, 0), after.length - 1)].id;
}

export function afterReviewPost(
  state: ReviewsState,
  use: BreakglassReviewPayload,
  outcome: ReviewedHere['outcome'],
  summary: string,
): ReviewsState {
  const reviews = state.reviews.filter((review) => review.id !== use.id);
  return {
    reviews,
    highlightedId: highlightNear(state.reviews, reviews, use.id),
    reviewedHere: [...state.reviewedHere, { useId: use.id, outcome, summary, use }],
  };
}

function withoutUse(state: ReviewsState, useId: string): ReviewsState {
  const reviews = state.reviews.filter((review) => review.id !== useId);
  const highlightedId = highlightedReview(state.reviews, state.highlightedId)?.id ?? null;
  return { ...state, reviews, highlightedId: highlightedId === null ? null : highlightNear(state.reviews, reviews, highlightedId) };
}

function withUse(state: ReviewsState, use: BreakglassReviewPayload): ReviewsState {
  if (state.reviews.some((review) => review.id === use.id)) return state;
  const later = state.reviews.findIndex((review) => review.started_at > use.started_at);
  const at = later === -1 ? state.reviews.length : later;
  return { ...state, reviews: [...state.reviews.slice(0, at), use, ...state.reviews.slice(at)] };
}

function withoutLastRecord(state: ReviewsState): ReviewsState {
  return { ...state, reviewedHere: state.reviewedHere.slice(0, -1) };
}

export function afterReviewRefused(state: ReviewsState, use: BreakglassReviewPayload, code: string): ReviewsState {
  return code === 'already_reviewed' ? withoutUse(state, use.id) : state;
}

export function afterUndoRefused(state: ReviewsState, code: string): ReviewsState {
  const last = state.reviewedHere[state.reviewedHere.length - 1];
  if (last === undefined) return state;
  if (code !== 'not_reviewed') return withoutLastRecord(state);
  return { ...withUse(withoutLastRecord(state), last.use), highlightedId: last.useId };
}

export function afterUndoPost(state: ReviewsState): ReviewsState {
  const last = state.reviewedHere[state.reviewedHere.length - 1];
  if (last === undefined) return state;
  return { ...withUse(withoutLastRecord(state), last.use), highlightedId: last.useId };
}

export function lateReviewAnswer(state: ReviewsState, use: BreakglassReviewPayload, code: string | null): ReviewsState {
  return code === null || code === 'already_reviewed' ? withoutUse(state, use.id) : state;
}

export function lateUndoAnswer(state: ReviewsState, use: BreakglassReviewPayload, code: string | null): ReviewsState {
  return code === null || code === 'not_reviewed' ? withUse(state, use) : state;
}

export function refreshedReviews(state: ReviewsState, reviews: BreakglassReviewPayload[]): ReviewsState {
  const highlightedId = highlightedReview(state.reviews, state.highlightedId)?.id ?? null;
  return { ...state, reviews, highlightedId: highlightedId === null ? null : highlightNear(state.reviews, reviews, highlightedId) };
}

export function foldHeldChanges(opened: ReviewsState, held: readonly ReviewChange[]): ReviewsState {
  return held.reduce((state, change) => change(state), opened);
}

export function reviewRows(
  reviews: readonly BreakglassReviewPayload[],
  id: string | null,
  timeZone: string,
  privacy: boolean,
): ReviewRowView[] {
  const shown = highlightedReview(reviews, id);
  return reviews.map((review) => ({
    id: review.id,
    when: localDateTime(timeZone, review.started_at),
    user: review.user_name,
    patient: displayName(review.patient_name, privacy),
    reason: reasonLabel(review.reason_code),
    note: review.note,
    overdue: review.overdue,
    highlighted: review === shown,
  }));
}

export function reviewCardKey(key: string, row: BreakglassReviewPayload | null, undoable: boolean): ReviewKeyResult {
  if (key === 'u') return undoable ? { route: 'reviews.undo' } : { refusal: NOTHING_TO_UNDO };
  if (key !== 'r' && key !== 'f') return null;
  if (row === null) return { refusal: NOTHING_TO_REVIEW };
  if (key === 'r') return row.allowed_actions.includes('review') ? { route: 'reviews.review' } : { refusal: REVIEW_NOT_OFFERED };
  return row.allowed_actions.includes('flag') ? { route: 'reviews.flag' } : { refusal: FLAG_NOT_OFFERED };
}

export function reviewFailureText(code: string, message: string | null, status = 0): string {
  if (Object.hasOwn(REFUSALS, code)) return REFUSALS[code];
  return failureText(new ApiError(status, code, { error: code, message: message === '' ? null : message }));
}

export function reviewsOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) throw new ReviewsRefused(OFFICE_NOT_AVAILABLE);
  return office;
}
