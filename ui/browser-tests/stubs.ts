import type { FetchRule } from './browser.ts';

export function internalError(message: string | null = null): NonNullable<FetchRule['respond']> {
  const body = message === null ? { error: 'internal' } : { error: 'internal', message };
  return { status: 500, body };
}
