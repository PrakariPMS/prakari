import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { splitSections } from './notes.ts';
import {
  LANGUAGE_CODE_REFUSAL,
  PersonRefused,
  runUpdateDetails,
  type PersonDetailsBody,
  type UpdateFlow,
} from './personDetails.ts';
import { dispositionFilename } from './reports.ts';

describe('dispositionFilename regex', () => {
  it('extracts quoted and unquoted filenames from Content-Disposition and returns null when absent or blank', () => {
    assert.equal(dispositionFilename('attachment; filename="production-2026-10-01-2026-10-31.csv"'), 'production-2026-10-01-2026-10-31.csv');
    assert.equal(dispositionFilename('attachment; FILENAME=reactivation.csv; size=42'), 'reactivation.csv');
    assert.equal(dispositionFilename('attachment; filename=""'), null);
    assert.equal(dispositionFilename('inline'), null);
    assert.equal(dispositionFilename(null), null);
  });
});

describe('SOAP section prefix regex', () => {
  it('splits S, O, A and P prefixed lines into their sections', () => {
    assert.deepEqual(splitSections('S: pain\nO: fracture\nA: crack\nP: crown'), {
      S: 'pain',
      O: 'fracture',
      A: 'crack',
      P: 'crown',
    });
    assert.deepEqual(splitSections('S:no-space\nO:  two  spaces'), {
      S: 'no-space',
      O: ' two  spaces',
    });
  });

  it('puts text before any header into S and folds non-matching lines into the open section', () => {
    assert.deepEqual(splitSections('Pain on 14\nX: ignored prefix\nO: Fracture\nseen on bitewing'), {
      S: 'Pain on 14 X: ignored prefix',
      O: 'Fracture seen on bitewing',
    });
  });
});

describe('language-code regex', () => {
  function runWithCode(typedCode: string) {
    const inputs = ['Dima', typedCode];
    const selects = ['male', 'other', 'no', 'confirm'];
    const posts: PersonDetailsBody[] = [];
    const flow: UpdateFlow = {
      menu: {
        select: async () => selects.shift() ?? 'confirm',
        input: async () => inputs.shift() ?? '',
        wait: <T>(read: Promise<T>): Promise<T> => read,
      },
      patientName: 'Dmitri Kowalczyk',
      read: async () => ({ preferred_name: 'Dima', sex: 'male', language: 'ru', interpreter_needed: true }),
      save: async (body) => {
        posts.push(body);
      },
    };
    return { flow, posts };
  }

  it('accepts two- and three-letter ISO 639 codes after trimming and lowercasing', async () => {
    for (const [typed, expected] of [
      [' HMN ', 'hmn'],
      ['JA', 'ja'],
    ] as const) {
      const { flow, posts } = runWithCode(typed);
      await runUpdateDetails(flow);
      assert.deepEqual(posts, [{ preferred_name: 'Dima', sex: 'male', language: expected, interpreter_needed: false }]);
    }
  });

  it('refuses codes that are not two or three ASCII letters without saving', async () => {
    for (const bad of ['a', 'Russian', 'e1g', 'en-US']) {
      const { flow, posts } = runWithCode(bad);
      await assert.rejects(runUpdateDetails(flow), (error: unknown) => {
        assert.ok(error instanceof PersonRefused);
        assert.equal(error.message, LANGUAGE_CODE_REFUSAL);
        return true;
      });
      assert.deepEqual(posts, []);
    }
  });
});
