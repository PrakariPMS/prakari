import assert from 'node:assert/strict';
import { it } from 'node:test';
import { ApiError } from '../api/api.ts';
import { reloadFailureText, RELOAD_FAILED_MESSAGE, sendFailureText, undoFailureText } from './refusalText.ts';

const bodyless = (status: number, code: string) => new ApiError(status, code, { error: code, message: null });
const UNDO_KEY = '⌘Z';

it('a failed send or undo shows the server message when there is one', () => {
  const error = new ApiError(409, 'invalid_entry_date', { error: 'invalid_entry_date', message: 'Choose a valid entry date.' });
  assert.equal(sendFailureText(error), 'Choose a valid entry date.');
  assert.equal(undoFailureText(error, UNDO_KEY), 'Choose a valid entry date.');
});

it('a failed send without a message gets a sentence by what failed and never shows the code', () => {
  const cases: Array<[unknown, string]> = [
    [new Error('offline'), 'The server did not answer, so this entry may not be saved. Send it again.'],
    [bodyless(500, 'request_failed'), 'The server did not answer, so this entry may not be saved. Send it again.'],
    [bodyless(500, 'internal'), 'The server had an error, so this entry may not be saved. Send it again.'],
    [bodyless(403, 'forbidden'), 'You do not have permission to record this, so it was not saved.'],
    [bodyless(404, 'not_found'), 'Something this entry names could not be found, so it was not saved. Reopen the chart to read it again.'],
    [bodyless(400, 'malformed_body'), 'This entry could not be saved.'],
    [bodyless(409, 'idempotency_key_reused'), 'This entry could not be saved.'],
  ];
  for (const [error, sentence] of cases) assert.equal(sendFailureText(error), sentence);
});

it('a failed undo without a message gets a sentence that names the undo key where it tells the user to press it', () => {
  const cases: Array<[unknown, string]> = [
    [new Error('offline'), 'The server did not answer, so the undo may not have gone through. Press ⌘Z to undo again.'],
    [bodyless(500, 'request_failed'), 'The server did not answer, so the undo may not have gone through. Press ⌘Z to undo again.'],
    [bodyless(500, 'internal'), 'The server had an error, so the undo may not have gone through. Press ⌘Z to undo again.'],
    [bodyless(403, 'forbidden'), 'You do not have permission to undo this entry, so it stays on the chart.'],
    [bodyless(404, 'not_found'), 'The entry to undo could not be found, so nothing was changed. Reopen the chart to read it again.'],
    [bodyless(400, 'malformed_body'), 'This entry could not be undone.'],
  ];
  for (const [error, sentence] of cases) assert.equal(undoFailureText(error, UNDO_KEY), sentence);
  assert.match(undoFailureText(new Error('offline'), 'Ctrl+Z'), /Press Ctrl\+Z to undo again\.$/);
});

it('a failed chart reload gets the reload sentence whatever the error code or kind', () => {
  assert.equal(reloadFailureText(new ApiError(500, 'internal', { error: 'internal', message: null })), RELOAD_FAILED_MESSAGE);
  assert.equal(reloadFailureText(new ApiError(404, 'not_found')), RELOAD_FAILED_MESSAGE);
  assert.equal(reloadFailureText(new ApiError(403, 'forbidden')), RELOAD_FAILED_MESSAGE);
  assert.equal(reloadFailureText(new TypeError('Failed to fetch')), RELOAD_FAILED_MESSAGE);
});

it('a failed chart reload with a sign-out shows no sentence', () => {
  assert.equal(reloadFailureText(new ApiError(401, 'unauthorized')), '');
});
