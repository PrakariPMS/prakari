import { ApiError } from '../api/api.ts';
import { failureText, type FailureSentences } from '../failureText.ts';

export const RELOAD_FAILED_MESSAGE =
  'The chart could not be read again, so what it shows may be out of date. Reopen the chart to read it again.';

const SEND_SENTENCES: FailureSentences = {
  noAnswer: 'The server did not answer, so this entry may not be saved. Send it again.',
  serverError: 'The server had an error, so this entry may not be saved. Send it again.',
  forbidden: 'You do not have permission to record this, so it was not saved.',
  notFound: 'Something this entry names could not be found, so it was not saved. Reopen the chart to read it again.',
  other: 'This entry could not be saved.',
  unknownThrown: 'noAnswer',
};

export function sendFailureText(error: unknown): string {
  return failureText(error, SEND_SENTENCES);
}

export function undoFailureText(error: unknown, undoKey: string): string {
  return failureText(error, {
    noAnswer: `The server did not answer, so the undo may not have gone through. Press ${undoKey} to undo again.`,
    serverError: `The server had an error, so the undo may not have gone through. Press ${undoKey} to undo again.`,
    forbidden: 'You do not have permission to undo this entry, so it stays on the chart.',
    notFound: 'The entry to undo could not be found, so nothing was changed. Reopen the chart to read it again.',
    other: 'This entry could not be undone.',
    unknownThrown: 'noAnswer',
  });
}

export function reloadFailureText(error: unknown): string {
  return error instanceof ApiError && error.status === 401 ? '' : RELOAD_FAILED_MESSAGE;
}

export const STALE_VISIT_MESSAGE =
  'The visit or plan item this entry names could not be found, so nothing was recorded. The chart has been read again; send the line again.';
