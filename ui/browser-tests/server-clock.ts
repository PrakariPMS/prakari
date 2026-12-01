import assert from 'node:assert/strict';

import type { Browser } from './browser.ts';
import { officeLocal } from './chart.ts';

export const STUBBED_UTC_TIME = '17:30:00.000Z';

type SessionRead = { user_id: string; server_now: string };

export function pinnedInstant(officeDay: string): string {
  return `${officeDay}T${STUBBED_UTC_TIME}`;
}

export async function stubServerNow(
  page: Browser,
  token: string,
  serverNow?: (officeDay: string) => string,
): Promise<string> {
  const read = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(read.status, 200);
  const real = (await read.json()) as SessionRead;
  await page.open('/');
  const officeDay = (await officeLocal(page, real.server_now)).slice(0, 10);
  if (serverNow !== undefined) {
    await page.setFetchRules([
      { urlIncludes: '/api/session', method: 'GET', respond: { body: { ...real, server_now: serverNow(officeDay) } } },
    ]);
  }
  return officeDay;
}

export async function pinOfficeClock(page: Browser, token: string): Promise<void> {
  const officeDay = await stubServerNow(page, token, pinnedInstant);
  const offsetMs = Date.parse(pinnedInstant(officeDay)) - Date.now();
  await page.evalScript(`(() => { sessionStorage.setItem('__abClockOffsetMs', '${offsetMs}'); return true; })()`);
}
