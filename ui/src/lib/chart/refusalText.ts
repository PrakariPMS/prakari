import { ApiError } from '../api/api.ts';
import { failureText, type FailureSentences } from '../failureText.ts';

export const RELOAD_FAILED_MESSAGE =
  'Could not refresh the chart, so what it shows may be out of date. Reopen the chart to refresh it.';

const SEND_SENTENCES: FailureSentences = {
  noAnswer: 'Could not reach Prakari, so this entry may not be saved. Try again.',
  serverError: 'Prakari ran into a problem, so this entry may not be saved. Try again.',
  forbidden: 'You do not have permission to record this, so it was not saved.',
  notFound: 'Something this entry names could not be found, so it was not saved. Reopen the chart to refresh it.',
  other: 'This entry could not be saved.',
  unknownThrown: 'noAnswer',
};

export function sendFailureText(error: unknown): string {
  return failureText(error, SEND_SENTENCES);
}

export function undoFailureText(error: unknown, undoKey: string): string {
  return failureText(error, {
    noAnswer: `Could not reach Prakari, so the undo may not have gone through. Press ${undoKey} to try again.`,
    serverError: `Prakari ran into a problem, so the undo may not have gone through. Press ${undoKey} to try again.`,
    forbidden: 'You do not have permission to undo this entry, so it stays on the chart.',
    notFound: 'The entry to undo could not be found, so nothing was changed. Reopen the chart to refresh it.',
    other: 'This entry could not be undone.',
    unknownThrown: 'noAnswer',
  });
}

export function reloadFailureText(error: unknown): string {
  return error instanceof ApiError && error.status === 401 ? '' : RELOAD_FAILED_MESSAGE;
}

export const STALE_VISIT_MESSAGE =
  'The visit or plan item this entry names could not be found, so nothing was recorded. The chart has been refreshed; try again.';
