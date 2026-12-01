import assert from 'node:assert/strict';

import type { Browser, FetchEntry } from './browser.ts';
import { delay, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';

const VISIT_WRITE = /\/api\/appointments\/[^/]+\/(arrive|seat|cancel|reschedule|rebook|confirm|left-message|check-out|no-show)$/;
const BOOKING_WRITE = /\/api\/appointments$/;
const REBOOK_WRITE = /\/api\/appointments\/[^/]+\/rebook$/;

export async function waitForFetch(page: Browser, cursor: number, path: string, method = 'GET'): Promise<FetchEntry> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const found = (await page.fetchLog()).slice(cursor).find((entry) => entry.url.includes(path) && entry.method === method && entry.done);
    if (found) return found;
    await delay(50);
  }
  throw new Error(`timed out waiting for ${method} ${path}`);
}

function undoUrl(entry: FetchEntry, appointmentId: string): string {
  if (BOOKING_WRITE.test(entry.url) || REBOOK_WRITE.test(entry.url)) return `/api/appointments/${appointmentId}/undo`;
  return entry.url.replace(/\/[^/]+$/, '/undo');
}

export async function undoWrites(page: Browser, cursor: number): Promise<void> {
  await page.setFetchRules([]);
  const entries = (await page.fetchLog()).slice(cursor);
  const undone = new Set(entries.filter((entry) => entry.ok && entry.url.endsWith('/undo')).map((entry) => (JSON.parse(entry.requestBody) as { event_id: string }).event_id));
  const writes = entries.filter((entry) => entry.method === 'POST' && (VISIT_WRITE.test(entry.url) || BOOKING_WRITE.test(entry.url)));
  for (const entry of writes.reverse()) {
    const finished = entry.done ? entry : await waitForFetch(page, cursor, entry.url, 'POST');
    if (!finished.ok) continue;
    const body = JSON.parse(finished.responseBody) as { event_id: string; appointment_id?: string };
    assert.match(body.event_id, /^[0-9A-HJKMNP-TV-Z]{26}$/);
    if (undone.has(body.event_id)) continue;
    const url = undoUrl(finished, body.appointment_id ?? '');
    const response = await pageJson(page, url, { method: 'POST', body: { event_id: body.event_id } });
    assert.equal(response.ok, true, `cleanup ${url}: ${JSON.stringify(response.body)}`);
    undone.add(body.event_id);
  }
}
