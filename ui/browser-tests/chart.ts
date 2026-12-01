import assert from 'node:assert/strict';
import { it } from 'node:test';

import { Browser, expectLocator as expect, guard, PERMISSIONS_PROBE, type FetchEntry, type Locator } from './browser.ts';
import { waitDeadline } from './deadline.ts';
import { parseRoute } from '../src/lib/menu/currentPatient.ts';
import { DEMO_USERS } from './demo-users.ts';

export const CLINICIAN_USER_ID = DEMO_USERS.clinician;
export const DENTIST_ID = '01JD0000000000000000000030';
export const PLANNED_EXTRACTION =
  'Mark DEMO-EXT on #32 completed today by Dr. Naomi Abernathy? This posts the procedure.';
export const NO_EDITION = 'No code edition is in force for this date; a procedure line cannot be recorded.';
export const NO_PROVIDER = "No provider to record this under; open the chart from today's visit";
export const VISIT_READ_FAILED = 'The schedule could not be read.';
export const PROCEDURE_PROVIDER = 'Dr. Naomi Abernathy';
export const CHART_VISIT_PROVIDER = 'Dr. Imani Cole';
const CLEANUP_BUDGET_MS = 20_000;

export function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function withinBudget<T>(ms: number, work: () => Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`exceeded ${ms}ms`)), ms);
  });
  try {
    return await Promise.race([work(), timeout]);
  } finally {
    if (timer) clearTimeout(timer);
  }
}

const MARISOL = 'Marisol Vega';

export async function openDayBook(page: Browser, userId: string): Promise<void> {
  await page.signInAs(userId);
  await page.open('/');
  if (page.hasFetchRules()) await page.reload();
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
}

async function openChartNamedAs(page: Browser, userId: string, name: string, ready: Locator[]): Promise<void> {
  const token = await page.signInAs(userId);
  const response = await page.request(`/api/people?q=${encodeURIComponent(name)}`, {
    headers: { cookie: `session=${token}` },
  });
  assert.equal(response.ok, true);
  const people = (await response.json()) as Array<{ chart_id: string | null; display_name: string }>;
  const match = people.find((person) => person.display_name.startsWith(name) && person.chart_id);
  assert.ok(match?.chart_id);
  if (page.hasFetchRules()) await page.open('/');
  await page.open(`/#chart=${encodeURIComponent(match.chart_id ?? '')}`);
  await page.waitUntilAll(
    ready.map((locator) => locator.probe('result.found && result.visible')),
    'the chart to be visible',
  );
}

export async function signIn(page: Browser): Promise<void> {
  await openDayBook(page, DEMO_USERS.frontDesk);
}

export async function signInClinician(page: Browser): Promise<void> {
  await openDayBook(page, DEMO_USERS.clinician);
}

export async function openMarisolChart(page: Browser): Promise<void> {
  await openChartNamedAs(page, DEMO_USERS.frontDesk, MARISOL, [page.getByTestId('odontogram')]);
}

export async function openChartAsClinician(page: Browser, name: string): Promise<void> {
  await openChartNamedAs(page, DEMO_USERS.clinician, name, [
    page.getByTestId('odontogram'),
    page.getByTestId('quick-line'),
  ]);
}

export async function openMarisolAsClinician(page: Browser): Promise<void> {
  await openChartAsClinician(page, MARISOL);
}

export async function reloadIntoPerio(page: Browser): Promise<void> {
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

export async function chartIdOf(page: Browser): Promise<string> {
  const hash = await page.evaluate(() => window.location.hash);
  return parseRoute(String(hash)).chartId ?? '';
}

export async function pageJson(
  page: Browser,
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<{ ok: boolean; status: number; body: unknown }> {
  const method = init?.method ?? 'GET';
  const body = init && Object.prototype.hasOwnProperty.call(init, 'body') ? `, body: ${JSON.stringify(JSON.stringify(init.body))}` : '';
  const script = `(() => fetch(${JSON.stringify(path)}, { method: ${JSON.stringify(method)}, credentials: 'same-origin', headers: { 'content-type': 'application/json' }${body} }).then(async (response) => { const text = await response.text(); let parsed = null; if (text !== '') { try { parsed = JSON.parse(text); } catch { parsed = text; } } return { ok: response.ok, status: response.status, body: parsed }; }))()`;
  const data = await page.evalScript(script, 15_000);
  const result = data.result as { ok?: boolean; status?: number; body?: unknown } | undefined;
  if (!result || typeof result.ok !== 'boolean' || typeof result.status !== 'number') {
    throw new Error(`no response for ${path}`);
  }
  return { ok: result.ok, status: result.status, body: result.body ?? null };
}

export async function chartIdNamed(page: Browser, query: string): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(query)}`);
  assert.equal(response.ok, true);
  const people = response.body as Array<{ chart_id: string | null; display_name: string }>;
  const match = people.find((person) => person.display_name.startsWith(query) && person.chart_id);
  assert.ok(match?.chart_id);
  return match.chart_id ?? '';
}

export async function openChart(page: Browser, chartId: string): Promise<void> {
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
}

export async function openNamedChart(page: Browser, query: string): Promise<string> {
  const chartId = await chartIdNamed(page, query);
  await openChart(page, chartId);
  return chartId;
}

export async function firstOfficeId(page: Browser): Promise<string> {
  const response = await pageJson(page, '/api/offices');
  assert.equal(response.ok, true);
  const offices = response.body as Array<{ id: string }>;
  const id = offices[0]?.id ?? '';
  assert.notEqual(id, '');
  return id;
}

export function differentId(id: string): string {
  const chars = id.split('');
  const last = chars.length - 1;
  chars[last] = chars[last] === '0' ? '1' : '0';
  return chars.join('');
}

export async function stubTodaysVisit(page: Browser, body: unknown): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/today-visit', method: 'GET', respond: { status: 200, body } }]);
}

export async function failTodaysVisit(page: Browser): Promise<void> {
  await page.setFetchRules([
    {
      urlIncludes: '/today-visit',
      method: 'GET',
      respond: { status: 500, body: { error: 'schedule_unavailable', message: VISIT_READ_FAILED } },
    },
  ]);
}

export async function withNoEditionInForce(page: Browser): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/procedure-codes', method: 'GET', clearCodeEdition: true }]);
}

export async function dropChartRecord(page: Browser): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'chart.record' }]);
}

export async function officeLocal(page: Browser, stamp: string): Promise<string> {
  const response = await pageJson(page, '/api/offices');
  assert.equal(response.ok, true);
  const zone = (response.body as Array<{ timezone: string }>)[0]?.timezone ?? '';
  assert.notEqual(zone, '');
  const instant = new Date(stamp.includes('T') ? stamp : `${stamp.replace(' ', 'T')}Z`);
  return instant.toLocaleString('sv-SE', { timeZone: zone }).slice(0, 16);
}

export async function holdFirstChartPost(page: Browser): Promise<void> {
  await page.setFetchRules([
    {
      urlIncludes: '/commands',
      method: 'POST',
      holdFirst: true,
      skipBodyIncludes: '"undo"',
      holdUntilReleased: true,
    },
  ]);
}

export async function rewriteSecondFinding(page: Browser): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/commands', method: 'POST', rewriteSecondFinding: true }]);
}

export async function typeText(page: Browser, field: Locator, text: string): Promise<void> {
  await field.focus();
  let value = '';
  for (const character of text) {
    await page.press(character === ' ' ? 'Space' : character);
    value += character;
    await expect(field).toHaveValue(value);
  }
}

export async function commandPostsSince(page: Browser, cursor: number): Promise<FetchEntry[]> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
}

export async function assertNoCommandPosts(page: Browser, cursor: number): Promise<void> {
  assert.equal((await commandPostsSince(page, cursor)).length, 0);
}

export async function waitForCommands(page: Browser, cursor: number, count: number): Promise<FetchEntry[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const posts = (await commandPostsSince(page, cursor)).filter((entry) => entry.done);
    if (posts.length >= count) return posts;
    await delay(50);
  }
  throw new Error(`timed out waiting for ${count} chart commands`);
}

export async function waitForCommand(
  page: Browser,
  cursor: number,
  match: (entry: FetchEntry) => boolean = () => true,
): Promise<FetchEntry> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const found = (await commandPostsSince(page, cursor)).find((entry) => entry.done && match(entry));
    if (found) return found;
    await delay(50);
  }
  throw new Error('timed out waiting for a chart command');
}

export function requestJson<T>(entry: FetchEntry): T {
  return JSON.parse(entry.requestBody) as T;
}

export function commandIdsOf(entry: FetchEntry): string[] {
  const parsed = JSON.parse(entry.responseBody) as { command_id?: string; command_ids?: string[] };
  if (Array.isArray(parsed.command_ids) && parsed.command_ids.length > 0) return parsed.command_ids;
  if (typeof parsed.command_id === 'string' && parsed.command_id !== '') return [parsed.command_id];
  return [];
}

const NOT_UNDOABLE_COMMAND =
  /"command":"(add_note_revision|sign_note|record_history|revise_history|history_entered_in_error|history_inactivated|premed_taken|no_known_allergies|review_history|acknowledge_history|accept_plan_item|decline_plan_item|set_plan_item_referred|set_plan_phase_target|link_plan_alternatives|send_lab_case|advance_lab_case|receive_lab_case|record_lab_invoice|link_lab_case_visit)"/;

function createdIds(log: FetchEntry[]): string[] {
  const ids: string[] = [];
  for (const entry of log) {
    if (!entry.done || !entry.ok || entry.method !== 'POST' || !entry.url.includes('/commands')) continue;
    if (entry.requestBody.includes('"undo"') || entry.requestBody.includes('enter_in_error')) continue;
    if (NOT_UNDOABLE_COMMAND.test(entry.requestBody)) continue;
    ids.push(...commandIdsOf(entry));
  }
  return ids;
}

function undoneIds(log: FetchEntry[]): Set<string> {
  const ids = new Set<string>();
  for (const entry of log) {
    if (!entry.done || !entry.ok || entry.method !== 'POST' || !entry.url.includes('/commands')) continue;
    if (!entry.requestBody.includes('"undo"')) continue;
    const parsed = JSON.parse(entry.requestBody) as { commands?: Array<{ undone_command_id?: string }> };
    for (const command of parsed.commands ?? []) {
      if (command.undone_command_id) ids.add(command.undone_command_id);
    }
  }
  return ids;
}

function pendingUndoIds(tracked: string[], log: FetchEntry[]): string[] {
  const undone = undoneIds(log);
  const ordered = [...tracked, ...createdIds(log)];
  const seen = new Set<string>();
  const unique: string[] = [];
  for (const id of ordered) {
    if (id === '' || undone.has(id) || seen.has(id)) continue;
    seen.add(id);
    unique.push(id);
  }
  return unique.reverse();
}

export async function settleAndUndo(page: Browser, tracked: string[]): Promise<void> {
  await withinBudget(CLEANUP_BUDGET_MS, async () => {
    await page.releaseHold().then(() => true).catch(() => false);
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const log = await page.fetchLog().catch(() => []);
      const inflight = log.some((entry) => entry.method === 'POST' && entry.url.includes('/commands') && !entry.done);
      if (!inflight) break;
      await delay(50);
    }
    const log = await page.fetchLog().catch(() => []);
    const ids = pendingUndoIds(tracked, log);
    if (ids.length === 0) return;
    const chartId = await chartIdOf(page);
    if (chartId === '') throw new Error('cleanup has command ids but no chart hash');
    const cookie = await page.sessionCookie();
    for (const id of ids) {
      const response = await fetch(new URL(`/api/charts/${encodeURIComponent(chartId)}/commands`, page.baseURL), {
        method: 'POST',
        headers: { 'content-type': 'application/json', cookie: `session=${cookie}` },
        body: JSON.stringify({
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'undo', undone_command_id: id, reason: 'Undone from the chart quick line' }],
        }),
        signal: AbortSignal.timeout(waitDeadline()),
      });
      if (!response.ok) throw new Error(`undo ${id} returned ${response.status}`);
    }
  });
}

export async function cleanupEnteredInError(page: Browser, chartId: string, findingId: string): Promise<void> {
  await withinBudget(CLEANUP_BUDGET_MS, async () => {
    await signInClinician(page);
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'enter_in_error', stream: { finding: findingId }, reason: 'test cleanup' }],
      },
    });
    if (!response.ok) throw new Error(`enter_in_error returned ${response.status}`);
  });
}

type ChartTestExtra = {
  undo?: boolean;
  after?: () => Promise<void>;
};

export function bindChartTests(
  page: Browser,
): (name: string, run: (ids: string[]) => Promise<void>, extra?: boolean | ChartTestExtra) => void {
  return (name, run, extra = false) => {
    const undo = typeof extra === 'boolean' ? extra : extra.undo === true;
    const after = typeof extra === 'boolean' ? null : extra.after ?? null;
    it(name, async () => {
      const ids: string[] = [];
      const problems: unknown[] = [];
      try {
        await guard(page, name, () => run(ids));
      } catch (error) {
        problems.push(error);
      }
      if (undo) {
        try {
          await settleAndUndo(page, ids);
        } catch (error) {
          problems.push(error);
        }
      }
      if (after) {
        try {
          await after();
        } catch (error) {
          problems.push(error);
        }
      }
      if (problems.length === 1) throw problems[0];
      if (problems.length > 1) {
        throw new Error(problems.map((error) => (error instanceof Error ? error.message : String(error))).join('\n'));
      }
    });
  };
}

export async function postQuickLine(page: Browser, line: string, preview: string, ids: string[]): Promise<string> {
  await typeText(page, page.getByTestId('quick-line'), line);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor, (item) => item.ok);
  const recorded = commandIdsOf(entry);
  ids.push(...recorded);
  return recorded[0] ?? '';
}

export type HeaderRows = {
  rowOneHeight: number;
  rowOneChips: string[];
  overflowChips: string[];
  rowOneKinds: string[];
  overflowKinds: string[];
  rowOneFits: boolean;
  nextWouldFit: boolean | null;
  overflowBelow: boolean | null;
  overflowSpan: number | null;
};

async function readHeaderRows(page: Browser): Promise<HeaderRows> {
  const rows = await page.evaluate(() => {
    const header = document.querySelector('[data-testid="chart-banner"]');
    const rowOne = document.querySelector('[data-testid="banner-chips"]');
    if (!header || !rowOne) return null;
    const box = header.getBoundingClientRect();
    const overflow = document.querySelector('[data-testid="banner-overflow"]');
    const firstRow = [...header.children].filter((child) => child !== overflow);
    const rowOneBottom = Math.max(...firstRow.map((child) => child.getBoundingClientRect().bottom));
    const pills = (root: Element | null) => (root ? [...root.querySelectorAll('.chip-pill')] : []);
    const gap = 4;
    const widths = pills(rowOne).map((pill) => pill.getBoundingClientRect().width);
    const used = widths.reduce((sum, width) => sum + width, 0) + gap * Math.max(0, widths.length - 1);
    const next = pills(overflow)[0]?.getBoundingClientRect().width;
    const overflowBox = overflow?.getBoundingClientRect() ?? null;
    return {
      rowOneHeight: rowOneBottom - box.top,
      rowOneChips: pills(rowOne).map((pill) => pill.getAttribute('data-testid') ?? ''),
      overflowChips: pills(overflow).map((pill) => pill.getAttribute('data-testid') ?? ''),
      rowOneKinds: pills(rowOne).map((pill) => pill.getAttribute('data-kind') ?? ''),
      overflowKinds: pills(overflow).map((pill) => pill.getAttribute('data-kind') ?? ''),
      rowOneFits: rowOne.scrollWidth <= rowOne.clientWidth + 1,
      nextWouldFit: next === undefined ? null : used + (widths.length > 0 ? gap : 0) + next <= rowOne.clientWidth,
      overflowBelow: overflowBox === null ? null : overflowBox.top >= rowOneBottom - 1,
      overflowSpan: overflowBox === null ? null : overflowBox.width / box.width,
    };
  });
  assert.ok(rows);
  return rows as HeaderRows;
}

const BANNER_FIT_TIMEOUT_MS = waitDeadline();
const BANNER_FIT_POLL_MS = 25;

export type BannerFit = { width: number | null; fitWidth: number | null };

export async function bannerFit(page: Browser): Promise<BannerFit> {
  return page.evaluate(() => {
    const header = document.querySelector('[data-testid="chart-banner"]');
    const fitWidth = header?.getAttribute('data-fit-width');
    return {
      width: header?.clientWidth ?? null,
      fitWidth: fitWidth === null || fitWidth === undefined ? null : Number(fitWidth),
    };
  });
}

async function waitForBannerFit(page: Browser): Promise<number | null> {
  const deadline = Date.now() + BANNER_FIT_TIMEOUT_MS;
  for (;;) {
    const state = await bannerFit(page);
    if (state.width === null || state.width === state.fitWidth) return state.width;
    if (Date.now() >= deadline) {
      throw new Error(`the banner did not re-fit to its ${state.width}px width within ${BANNER_FIT_TIMEOUT_MS}ms`);
    }
    await delay(BANNER_FIT_POLL_MS);
  }
}

export async function assertBannerFitted(page: Browser): Promise<void> {
  assert.notEqual(await waitForBannerFit(page), null);
}

export async function resizeChartViewport(page: Browser, width: number, height: number): Promise<void> {
  await page.setViewport(width, height);
  await waitForBannerFit(page);
}

const HEADER_SETTLE_MS = 100;
const HEADER_SETTLE_TIMEOUT_MS = waitDeadline();

export async function headerRows(page: Browser): Promise<HeaderRows> {
  const deadline = Date.now() + HEADER_SETTLE_TIMEOUT_MS;
  let previous = await readHeaderRows(page);
  while (Date.now() < deadline) {
    await delay(HEADER_SETTLE_MS);
    const current = await readHeaderRows(page);
    if (JSON.stringify(current) === JSON.stringify(previous)) return current;
    previous = current;
  }
  return previous;
}

export function assertHeaderRule(rows: HeaderRows): void {
  assert.equal(rows.rowOneHeight <= 52, true, `header row one is ${rows.rowOneHeight}px tall`);
  assert.equal(rows.rowOneFits, true, 'the chips on row one overflow it');
  if (rows.overflowChips.length === 0) return;
  assert.equal(rows.nextWouldFit, false, 'a chip went to row two although it fit on row one');
  assert.equal(rows.overflowBelow, true);
  assert.equal((rows.overflowSpan ?? 0) > 0.9, true, `row two spans ${rows.overflowSpan} of the header`);
  const alertsBelow = rows.overflowKinds.some((kind) => kind.startsWith('alert'));
  assert.equal(alertsBelow, false, 'an alert chip went to row two');
}
