import assert from 'node:assert/strict';
import { it } from 'node:test';

import type { AppointmentPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { undoWrites } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard, type FetchEntry, type Locator } from './browser.ts';
import { delay, settleAndUndo } from './chart.ts';
import { waitDeadline } from './deadline.ts';

type Cleanup = (cursor: number) => Array<() => Promise<void>>;

function undoCleanup(page: Browser): Cleanup {
  return (cursor) => [() => undoWrites(page, cursor), () => settleAndUndo(page, [])];
}

export async function runKeyboardTest(
  page: Browser,
  name: string,
  run: () => Promise<void>,
  cleanup: Cleanup = undoCleanup(page),
): Promise<void> {
  const cursor = await page.fetchCursor();
  const problems: unknown[] = [];
  const body = async () => {
    await run();
    if (!page.keyboardOnlyActive()) throw new Error('the test never started keyboard-only mode');
  };
  const closing = async () => {
    if (page.keyboardOnlyActive()) await page.endKeyboardOnly();
  };
  for (const step of [() => guard(page, name, body), closing, ...cleanup(cursor)]) {
    try {
      await step();
    } catch (error) {
      problems.push(error);
    }
  }
  if (problems.length === 1) throw problems[0];
  if (problems.length > 1) {
    throw new Error(problems.map((error) => (error instanceof Error ? error.message : String(error))).join('\n'));
  }
}

export function bindKeyboardTests(page: Browser): (name: string, run: () => Promise<void>) => void {
  return (name, run) => {
    it(name, () => runKeyboardTest(page, name, run));
  };
}

export type Opening = { date: string; time: string; chair: string };

export function parseOpening(label: string): Opening {
  const match = /^(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}) · .+ · (.+)$/.exec(label.trim());
  assert.ok(match, `not an opening row: ${label}`);
  return { date: match[1], time: match[2], chair: match[3] };
}

const REQUESTS_SETTLE_TIMEOUT_MS = waitDeadline();
const REQUESTS_SETTLE_POLL_MS = 150;

export async function untilRequestsSettle(page: Browser): Promise<void> {
  const deadline = Date.now() + REQUESTS_SETTLE_TIMEOUT_MS;
  let seen = -1;
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    if (log.length === seen && log.every((entry) => entry.done)) return;
    seen = log.length;
    await delay(REQUESTS_SETTLE_POLL_MS);
  }
  throw new Error('requests never settled');
}

const POSTS_SETTLE_TIMEOUT_MS = waitDeadline();
const POSTS_SETTLE_POLL_MS = 50;

async function finishedPostsTo(page: Browser, cursor: number, pattern: RegExp): Promise<FetchEntry[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && pattern.test(entry.url) && entry.done);
}

export async function settledPostsTo(page: Browser, cursor: number, pattern: RegExp, count: number): Promise<FetchEntry[]> {
  const deadline = Date.now() + POSTS_SETTLE_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const posts = await finishedPostsTo(page, cursor, pattern);
    if (posts.length >= count) return posts;
    await delay(POSTS_SETTLE_POLL_MS);
  }
  return finishedPostsTo(page, cursor, pattern);
}

export async function highlightedOpening(page: Browser): Promise<Opening> {
  return parseOpening(await page.locator('[data-testid^="menu-row-slot:"].hi .label').text());
}

export async function landedVisit(page: Browser, appointmentId: string, opening: Opening): Promise<AppointmentPayload> {
  const deadline = Date.now() + waitDeadline();
  let last = 'no day book';
  while (Date.now() < deadline) {
    const book = await liveBook(page);
    const visit = book.appointments.find((entry) => entry.appointment_id === appointmentId);
    if (visit) {
      const chair = book.operatories.find((operatory) => operatory.id === visit.operatory_id)?.name ?? '';
      last = `${visit.starts_local} in ${chair}`;
      if (visit.starts_local.slice(0, 10) === opening.date && visit.starts_local.slice(11, 16) === opening.time && chair === opening.chair) return visit;
    }
    await delay(100);
  }
  throw new Error(`visit ${appointmentId} is at ${last}, not ${opening.date} ${opening.time} in ${opening.chair}`);
}

export async function liveBook(page: Browser): Promise<DayBookPayload> {
  await page.run(['wait', '--fn', 'globalThis.__abDayBook !== undefined']);
  const result = await page.evalScript('globalThis.__abDayBook');
  return result.result as DayBookPayload;
}

export async function visitAllowing(page: Browser, action: string, flow: AppointmentPayload['flow'] | 'any' = null): Promise<AppointmentPayload> {
  const visit = (await liveBook(page)).appointments.find(
    (entry) => entry.status !== 'cancelled' && (flow === 'any' || entry.flow === flow) && entry.allowed_actions.some((allowed) => allowed === action),
  );
  assert.ok(visit, `no visit allowing ${action}`);
  return visit;
}

export async function visitNamed(page: Browser, name: string, action: string): Promise<AppointmentPayload> {
  const visit = (await liveBook(page)).appointments.find((entry) => entry.patient_name === name);
  assert.ok(visit, `no visit for ${name}`);
  assert.ok(visit.allowed_actions.some((allowed) => allowed === action), `${name} does not allow ${action}`);
  return visit;
}

export function visitCard(page: Browser, visit: AppointmentPayload): Locator {
  const name = visit.patient_name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return page.getByRole('button', { name: new RegExp(`^${name},`) });
}

const SELECTED_CARD = '[data-testid="appointment-card"][aria-pressed="true"]';
const SELECTION_STEP_BUDGET_MS = 10_000;

async function selectedCardId(page: Browser): Promise<string | null> {
  const read = await page.evalScript(`document.querySelector('${SELECTED_CARD}')?.dataset.appointmentId ?? null`);
  return read.result as string | null;
}

async function selectionMovedFrom(page: Browser, previous: string | null): Promise<boolean> {
  const deadline = Date.now() + SELECTION_STEP_BUDGET_MS;
  while (Date.now() < deadline) {
    if ((await selectedCardId(page)) !== previous) return true;
    await delay(50);
  }
  return false;
}

export async function selectVisitWithKeys(page: Browser, visit: AppointmentPayload): Promise<void> {
  const visits = (await liveBook(page)).appointments.filter((entry) => entry.status !== 'cancelled');
  for (let step = 0; step < visits.length; step += 1) {
    const before = await selectedCardId(page);
    await page.press('j');
    if (!(await selectionMovedFrom(page, before))) break;
    if ((await selectedCardId(page)) === visit.appointment_id) {
      await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
      return;
    }
  }
  throw new Error(`j never selected ${visit.patient_name}`);
}

export async function pressSequence(page: Browser, keys: string[]): Promise<void> {
  for (const key of keys) await page.press(key);
}

export async function typeIntoFocused(page: Browser, field: Locator, text: string): Promise<void> {
  let value = '';
  for (const character of text) {
    await page.press(character === ' ' ? 'Space' : character);
    value += character;
    await expect(field).toHaveValue(value);
  }
}
