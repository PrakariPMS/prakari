import { ApiError } from './api/api.ts';

export type FailureSentences = {
  noAnswer: string;
  serverError: string;
  forbidden: string;
  notFound: string;
  other: string;
  unknownThrown: 'noAnswer' | 'other';
};

export const GENERAL_FAILURE_SENTENCES: FailureSentences = {
  noAnswer: 'Could not reach Prakari. If you were saving something, check it before trying again.',
  serverError: 'Prakari ran into a problem. If you were saving something, check it before trying again.',
  forbidden: 'You do not have permission to do that.',
  notFound: 'That could not be found. Open it again.',
  other: 'That could not be done.',
  unknownThrown: 'other',
};

export function failureText(
  error: unknown,
  sentences: FailureSentences = GENERAL_FAILURE_SENTENCES,
): string {
  if (!(error instanceof ApiError)) {
    return error instanceof TypeError || sentences.unknownThrown === 'noAnswer'
      ? sentences.noAnswer
      : sentences.other;
  }
  if (error.code === 'request_failed') return sentences.noAnswer;
  if (error.body.message !== null) return error.body.message;
  if (error.status >= 500) return sentences.serverError;
  if (error.status === 403) return sentences.forbidden;
  if (error.status === 404) return sentences.notFound;
  return sentences.other;
}
