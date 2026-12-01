import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';
import { ApiError } from './api/api.ts';
import { sendFailureText, undoFailureText } from './chart/refusalText.ts';
import { failureText, GENERAL_FAILURE_SENTENCES, type FailureSentences } from './failureText.ts';
import { refusalText } from './menu/appointment.ts';
import { reviewFailureText } from './menu/breakglass.ts';

const SRC_ROOT = dirname(dirname(fileURLToPath(import.meta.url)));

const RAW_CODE_ALLOWED = new Set(['lib/api/api.ts', 'lib/failureText.ts']);

const LEAK_PATTERNS: ReadonlyArray<{ label: string; pattern: RegExp }> = [
  {
    label: 'interpolated error.code or body.error',
    pattern: /\$\{[^}]*(?:\berror\.code\b|\bbody\.error\b)/,
  },
  {
    label: 'error.code or body.error passed to a toast, notice or status setter',
    pattern:
      /(?:Toast|toast|Notice|notice|statusLine|refusal|failure)\s*(?:\(\s*(?:[^()\n]*\?\?\s*|[^()\n]*\|\|\s*|[^()\n]*:\s*)?|\s*=\s*[^()\n]*)(?:\berror\.code\b|\bbody\.error\b)(?!\s*[!=]=)/,
  },
  {
    label: 'fallback to error.code, body.error or bare code after message',
    pattern:
      /(?:\?\?|\|\||\?[^\n]*:)\s*(?:error\.code|body\.error)\b(?!\s*[!=]=)|message\b[^\n]*(?:\?\?|\|\||\?[^\n]*:)\s*code\b(?!\s*[!=]=)/,
  },
  {
    label: 'direct return of error.code or body.error',
    pattern: /\breturn\s+(?:error\.code|body\.error)\b/,
  },
  {
    label: 'raw request_failed literal',
    pattern: /['"`]request_failed['"`]/,
  },
];

function walkSourceFiles(dir: string): string[] {
  const found: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) found.push(...walkSourceFiles(full));
    else if ((entry.name.endsWith('.ts') || entry.name.endsWith('.svelte')) && !entry.name.endsWith('.test.ts')) {
      found.push(full);
    }
  }
  return found.sort();
}

function scanLeaks(file: string, source: string): string[] {
  const hits: string[] = [];
  const lines = source.split('\n');
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    for (const { label, pattern } of LEAK_PATTERNS) {
      if (label === 'raw request_failed literal' && RAW_CODE_ALLOWED.has(file)) continue;
      if (pattern.test(line)) {
        hits.push(`${file}:${index + 1}: ${label}: ${line.trim()}`);
      }
    }
  }
  return hits;
}

const bodyless = (status: number, code: string) => new ApiError(status, code, { error: code, message: null });

describe('failureText', () => {
  it('maps fetch TypeErrors and request_failed ApiErrors, even with a message, to the no-answer sentence', () => {
    const expected = 'The server did not answer. If you were saving something, check it before trying again.';
    assert.equal(failureText(new TypeError('Failed to fetch')), expected);
    assert.equal(failureText(bodyless(500, 'request_failed')), expected);
    assert.equal(failureText(bodyless(502, 'request_failed')), expected);
    assert.equal(
      failureText(new ApiError(409, 'request_failed', { error: 'request_failed', message: 'Nothing is owed.' })),
      expected,
    );
  });

  it('maps other non-ApiError thrown values to the generic other sentence', () => {
    const expected = 'That could not be done.';
    assert.equal(failureText(new Error('boom')), expected);
    assert.equal(failureText('boom'), expected);
    assert.equal(failureText(undefined), expected);
  });

  it('maps every non-ApiError thrown value to noAnswer when the set has unknownThrown set to noAnswer', () => {
    const chartSet: FailureSentences = {
      noAnswer: 'The server did not answer, so this entry may not be saved. Send it again.',
      serverError: 'The server had an error, so this entry may not be saved. Send it again.',
      forbidden: 'You do not have permission to record this, so it was not saved.',
      notFound: 'Something this entry names could not be found, so it was not saved. Reopen the chart to read it again.',
      other: 'This entry could not be saved.',
      unknownThrown: 'noAnswer',
    };
    const sendNoAnswer = 'The server did not answer, so this entry may not be saved. Send it again.';
    const undoNoAnswer = 'The server did not answer, so the undo may not have gone through. Press ⌘Z to undo again.';
    for (const thrown of [new Error('offline'), 'boom', undefined]) {
      assert.equal(failureText(thrown, chartSet), chartSet.noAnswer);
      assert.equal(sendFailureText(thrown), sendNoAnswer);
      assert.equal(undoFailureText(thrown, '⌘Z'), undoNoAnswer);
    }
  });

  it('maps 5xx, 403, 404 and other ApiErrors without a message to their general sentences', () => {
    assert.equal(
      failureText(bodyless(500, 'internal')),
      'The server had an error. If you were saving something, check it before trying again.',
    );
    assert.equal(
      failureText(bodyless(503, 'unavailable')),
      'The server had an error. If you were saving something, check it before trying again.',
    );
    assert.equal(failureText(bodyless(403, 'forbidden')), 'You do not have permission to do that.');
    assert.equal(failureText(bodyless(404, 'not_found')), 'That could not be found. Open it again.');
    assert.equal(failureText(bodyless(409, 'conflict')), 'That could not be done.');
    assert.equal(failureText(bodyless(422, 'invalid')), 'That could not be done.');
    assert.equal(failureText(bodyless(400, 'malformed_body')), 'That could not be done.');
  });

  it('preserves an empty string server message on failureText and the chart sets', () => {
    const chartSet: FailureSentences = {
      noAnswer: 'Chart no answer.',
      serverError: 'Chart server error.',
      forbidden: 'Chart forbidden.',
      notFound: 'Chart not found.',
      other: 'Chart other.',
      unknownThrown: 'noAnswer',
    };
    const emptyMessage = new ApiError(500, 'internal', { error: 'internal', message: '' });
    assert.equal(failureText(emptyMessage, chartSet), '');
    assert.equal(sendFailureText(emptyMessage), '');
    assert.equal(undoFailureText(emptyMessage, '⌘Z'), '');
    assert.equal(failureText(emptyMessage), '');
  });

  it('treats an empty string server message as absent in appointment refusalText and breakglass reviewFailureText', () => {
    assert.equal(refusalText({ error: 'refused', message: '' }), 'That could not be done.');
    assert.equal(
      refusalText({ error: 'internal', message: '' }, false, 500),
      'The server had an error. If you were saving something, check it before trying again.',
    );
    assert.equal(reviewFailureText('conflict', '', 409), 'That could not be done.');
    assert.equal(
      reviewFailureText('internal', '', 500),
      'The server had an error. If you were saving something, check it before trying again.',
    );
  });

  it('returns the server message when present across statuses', () => {
    const cases: Array<[number, string, string]> = [
      [500, 'internal', 'The ledger could not be read.'],
      [403, 'forbidden', 'This sign-in cannot close books.'],
      [404, 'not_found', 'That appointment is gone.'],
      [409, 'already_recorded', 'That step is already recorded.'],
      [422, 'invalid_amount', 'Enter an amount above zero.'],
    ];
    for (const [status, code, message] of cases) {
      assert.equal(failureText(new ApiError(status, code, { error: code, message })), message);
    }
  });

  it('uses a caller-supplied sentence set when given', () => {
    const custom: FailureSentences = {
      noAnswer: 'No answer custom.',
      serverError: 'Server error custom.',
      forbidden: 'Forbidden custom.',
      notFound: 'Not found custom.',
      other: 'Other custom.',
      unknownThrown: 'other',
    };
    assert.equal(failureText(new TypeError('Failed to fetch'), custom), 'No answer custom.');
    assert.equal(failureText(new Error('boom'), custom), 'Other custom.');
    assert.equal(failureText(bodyless(500, 'internal'), custom), 'Server error custom.');
    assert.equal(failureText(bodyless(403, 'forbidden'), custom), 'Forbidden custom.');
    assert.equal(failureText(bodyless(404, 'not_found'), custom), 'Not found custom.');
    assert.equal(failureText(bodyless(409, 'conflict'), custom), 'Other custom.');
  });

  it('general sentences never tell staff to send a request again', () => {
    for (const sentence of Object.values(GENERAL_FAILURE_SENTENCES)) {
      assert.equal(/send it again/i.test(sentence), false, sentence);
    }
  });
});

describe('no raw failure code leaks under ui/src', () => {
  it('catches interpolated, returned, fallback and setter leaks while allowing comparisons and ApiError construction', () => {
    const bad = [
      'showRegistrationToast(error.body.message ?? error.code);',
      "showRegistrationToast('request_failed');",
      'statusLine = `Failed: ${error.code}`;',
      'notice(`Problem: ${body.error}`);',
      'const text = body.message ?? body.error;',
      'const text = body.message ? body.message : body.error;',
      'return error.code;',
      'return message !== null && message !== "" ? message : code;',
    ];
    for (const line of bad) {
      assert.ok(scanLeaks('lib/Example.ts', line).length > 0, `expected leak hit for: ${line}`);
    }
    const safe = [
      "if (!(error instanceof ApiError) || error.code !== 'duplicate_patient') throw error;",
      "if (body.error !== 'replacement_still_booked') return null;",
      'return new ApiError(response.status, body.error, body, readCandidates(payload));',
      'failureText(new ApiError(status, body.error, { error: body.error, message: body.message ?? null }));',
      "if (!(error instanceof ApiError) || error.code === 'request_failed') return sentences.noAnswer;",
    ];
    for (const line of safe) {
      const target = line.includes('request_failed') ? 'lib/failureText.ts' : 'lib/Example.ts';
      assert.deepEqual(scanLeaks(target, line), [], `unexpected false positive for: ${line}`);
    }
  });

  it('no non-test file under ui/src leaks error.code, body.error or request_failed to user-visible text', () => {
    const leaks: string[] = [];
    for (const file of walkSourceFiles(SRC_ROOT)) {
      const rel = relative(SRC_ROOT, file).replaceAll('\\', '/');
      leaks.push(...scanLeaks(rel, readFileSync(file, 'utf8')));
    }
    assert.deepEqual(leaks, []);
  });
});
