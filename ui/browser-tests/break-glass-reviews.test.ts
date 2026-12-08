import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { BreakglassReviewPayload, OfficePayload, PermissionsPayload, SessionPayload } from '../src/lib/api/types.ts';
import { localDateTime } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry, type FetchRule } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { runKeyboardTest, pressSequence, typeIntoFocused } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-break-glass-reviews', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const { sessionFor, asUser, fieldsOf, patientWithCompleted, makeCurrent } = ledgerKit(page);

const REVIEW_POST = /\/api\/break-glass\/[^/]+\/review$/;
const UNDO_POST = /\/api\/break-glass\/[^/]+\/review\/undo$/;
const REVIEW_LIST = '/api/break-glass/reviews';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const NOTHING_TO_UNDO_SENTENCE = 'This card has not reviewed anything to undo.';
const REASON = 'patient_on_phone';
const REASON_SHOWN = 'Patient On Phone';
const WORKING_FADE_MS = 400;
const POLL_MS = 50;
const POLL_BUDGET_MS = 8_000;

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [clearPending]));
}

type Use = { id: string; user: string; patient: string; note: string };

async function peopleNamed(cookie: string, name: string): Promise<string> {
  const found = await asUser<Array<{ patient_id: string | null; display_name: string }>>(cookie, `/api/people?q=${encodeURIComponent(name)}`);
  const match = found.body.find((person) => person.display_name.startsWith(name) && person.patient_id);
  assert.ok(match?.patient_id, `no patient named ${name}`);
  return match.patient_id;
}

async function openUse(userId: string, patient: string, note: string): Promise<Use> {
  const cookie = await sessionFor(userId);
  const patientId = await peopleNamed(cookie, patient);
  const opened = await asUser<{ id: string }>(cookie, `/api/patients/${patientId}/break-glass`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), reason_code: REASON, reason_text: note },
  });
  assert.equal(opened.status, 200, JSON.stringify(opened.body));
  const listed = (await pending()).find((entry) => entry.id === opened.body.id);
  assert.ok(listed, 'the new use is not in the reviewer list');
  return { id: opened.body.id, user: listed.user_name, patient: listed.patient_name, note };
}

async function managerCookie(): Promise<string> {
  return sessionFor(DEMO_USERS.manager);
}

async function pending(): Promise<BreakglassReviewPayload[]> {
  const listed = await asUser<BreakglassReviewPayload[]>(await managerCookie(), REVIEW_LIST);
  assert.equal(listed.status, 200);
  return listed.body;
}

async function reviewAs(useId: string, outcome = 'reviewed'): Promise<number> {
  const done = await asUser<unknown>(await managerCookie(), `/api/break-glass/${useId}/review`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), outcome, note: null },
  });
  return done.status;
}

async function undoAs(useId: string): Promise<number> {
  const done = await asUser<unknown>(await managerCookie(), `/api/break-glass/${useId}/review/undo`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  return done.status;
}

async function clearPending(): Promise<void> {
  await page.setFetchRules([]).catch(() => undefined);
  for (const entry of await pending()) assert.equal(await reviewAs(entry.id), 200);
}

async function officeOf(): Promise<OfficePayload> {
  const offices = await asUser<OfficePayload[]>(await managerCookie(), '/api/offices');
  return offices.body[0];
}

async function permissionsOf(cookie: string): Promise<PermissionsPayload> {
  const office = await officeOf();
  const read = await asUser<PermissionsPayload>(cookie, `/api/permissions?office_id=${office.id}`);
  assert.equal(read.status, 200);
  return read.body;
}

async function twoUses(): Promise<[Use, Use]> {
  await clearPending();
  const first = await openUse(DEMO_USERS.clinician, 'Wren Ashdown', 'Looked up the chart before the call');
  const second = await openUse(DEMO_USERS.billing, 'Owen Mbeki', 'Needed the schedule for a billing question');
  return [first, second];
}

async function threeUses(): Promise<[Use, Use, Use]> {
  const [first, second] = await twoUses();
  const third = await openUse(DEMO_USERS.clinician, 'Marisol Vega', 'Checked the plan before a treatment visit');
  return [first, second, third];
}

async function until<T>(what: string, read: () => Promise<T>, expected: T): Promise<void> {
  const deadline = Date.now() + POLL_BUDGET_MS;
  let seen = await read();
  while (JSON.stringify(seen) !== JSON.stringify(expected)) {
    if (Date.now() > deadline) assert.deepEqual(seen, expected, what);
    await delay(POLL_MS);
    seen = await read();
  }
}

async function ids(selector: string): Promise<string[]> {
  const script = `[...document.querySelectorAll('${selector}')].map((node) => node.dataset.useId)`;
  return (await page.evalScript(script)).result as string[];
}

const shownIds = () => ids('[data-testid="review-row"]');
const highlightedIds = () => ids('[data-testid="review-row"][data-highlighted="true"]');

async function toast(): Promise<string> {
  return page.getByTestId('registration-toast').text();
}

async function reviewPosts(cursor: number, pattern = REVIEW_POST): Promise<FetchEntry[]> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && pattern.test(entry.url));
}

async function settledReviewPosts(cursor: number, count: number, pattern = REVIEW_POST): Promise<FetchEntry[]> {
  const deadline = Date.now() + POLL_BUDGET_MS;
  while (Date.now() < deadline) {
    const posts = (await reviewPosts(cursor, pattern)).filter((entry) => entry.done);
    if (posts.length >= count) return posts;
    await delay(POLL_MS);
  }
  throw new Error(`fewer than ${count} finished posts`);
}

function bodyOf(entry: FetchEntry): Record<string, unknown> {
  return JSON.parse(entry.requestBody) as Record<string, unknown>;
}

async function openAsManager(rules: FetchRule[] = []): Promise<void> {
  await page.setFetchRules(rules);
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
}

async function openCard(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'v']);
  await expect(page.getByTestId('reviews-card')).toBeVisible();
}

async function waitForRailLine(text: string | null): Promise<void> {
  if (text === null) await expect(page.getByTestId('reviews-line')).toHaveCount(0);
  else await expect(page.getByTestId('reviews-line')).toHaveText(text);
}

async function reviewWritten(): Promise<void> {
  await expect(page.getByTestId('registration-toast')).toBeVisible();
}

const LIST_FAILS: FetchRule = { method: 'GET', urlIncludes: REVIEW_LIST, respond: internalError() };

function useIdOf(entry: FetchEntry): string {
  return entry.url.split('/break-glass/')[1].split('/')[0];
}

function refusalStub(method: string, urlIncludes: string, error: string, message: string): FetchRule {
  return { method, urlIncludes, respond: { status: 409, body: { error, message } } };
}

test('g v opens the reviews card for a reviewer with every other user use listed oldest first, each with when, who, patient, reason and note', async () => {
  const [first, second, third] = await threeUses();
  const office = await officeOf();
  const listed = await pending();
  await openAsManager();
  await openCard();
  await expect(page.getByTestId('reviews-title')).toHaveText('Break-glass reviews');
  assert.deepEqual(await shownIds(), [first.id, second.id, third.id]);
  assert.deepEqual(await highlightedIds(), [first.id]);
  assert.deepEqual(await fieldsOf('review-row', ['when', 'user', 'patient', 'reason', 'note']), [
    [localDateTime(office.timezone, listed[0].started_at), first.user, first.patient, REASON_SHOWN, first.note],
    [localDateTime(office.timezone, listed[1].started_at), second.user, second.patient, REASON_SHOWN, second.note],
    [localDateTime(office.timezone, listed[2].started_at), third.user, third.patient, REASON_SHOWN, third.note],
  ]);
  assert.notEqual(first.user, second.user);
  assert.notEqual(first.patient, second.patient);
  await page.press('Escape');
  await expect(page.getByTestId('reviews-card')).toHaveCount(0);
});

test('the reviews card lists a use a reviewer opened themselves nowhere, and shows an empty sentence with nothing waiting', async () => {
  await clearPending();
  const own = await openUse(DEMO_USERS.clinician, 'Wren Ashdown', 'Looked up the chart before the call');
  assert.equal(await reviewAs(own.id), 200);
  await openAsManager();
  await openCard();
  await expect(page.getByTestId('reviews-empty')).toHaveText('No break-glass uses are waiting for review.');
  assert.deepEqual(await shownIds(), []);
});

test('g v is dimmed naming breakglass.review for a user without it, opens nothing and never reads the list', async () => {
  await twoUses();
  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();
  const held = (await permissionsOf(await sessionFor(DEMO_USERS.clinician))).held;
  assert.equal(held.includes('breakglass.review'), false);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'g']);
  const row = page.getByTestId('menu-row-goto.reviews');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs break-glass review access');
  await page.press('v');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText('Needs break-glass review access');
  await expect(page.getByTestId('reviews-card')).toHaveCount(0);
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes(REVIEW_LIST)), []);
  await waitForRailLine(null);
});

test('j and k move the highlight one use at a time and stop at both ends without posting', async () => {
  const [first, second, third] = await threeUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  const seen: string[][] = [];
  for (const key of ['j', 'j', 'j', 'k', 'k', 'k']) {
    await page.press(key);
    seen.push(await highlightedIds());
  }
  assert.deepEqual(seen, [[second.id], [third.id], [third.id], [second.id], [first.id], [first.id]]);
  assert.deepEqual(await reviewPosts(cursor, /break-glass/), []);
});

test('r marks the highlighted use reviewed, drops it from the list and moves the highlight to the use that took its place', async () => {
  const [first, second, third] = await threeUses();
  await openAsManager();
  await openCard();
  await page.press('j');
  const cursor = await page.fetchCursor();
  await page.press('r');
  const [posted] = await settledReviewPosts(cursor, 1);
  assert.equal(posted.url.endsWith(`/api/break-glass/${second.id}/review`), true);
  assert.deepEqual(
    { outcome: bodyOf(posted).outcome, note: bodyOf(posted).note, key: typeof bodyOf(posted).idempotency_key },
    { outcome: 'reviewed', note: null, key: 'string' },
  );
  await until('rows after the review', shownIds, [first.id, third.id]);
  await reviewWritten();
  await until('highlight after the review', highlightedIds, [third.id]);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Marked reviewed: ${second.user}'s use on ${second.patient}.`);
  assert.deepEqual((await pending()).map((entry) => entry.id), [first.id, third.id]);
});

test('r on the last use moves the highlight to the use above it', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('j');
  await page.press('r');
  await until('rows after the review', shownIds, [first.id]);
  await reviewWritten();
  await until('highlight after the review', highlightedIds, [first.id]);
  assert.deepEqual((await pending()).map((entry) => entry.id), [first.id]);
  assert.notEqual(second.id, first.id);
});

test('a second r typed while the review is still being sent posts nothing and a later r reviews the use that took its place', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/review', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await until('the first post is in flight', async () => (await reviewPosts(cursor)).length, 1);
    await page.press('r');
    await page.press('r');
  } finally {
    await page.releaseHold();
  }
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  await until('highlight after the review', highlightedIds, [second.id]);
  assert.equal((await reviewPosts(cursor)).length, 1);
  assert.deepEqual((await pending()).map((entry) => entry.id), [second.id]);
  assert.notEqual(first.id, second.id);
  await page.press('r');
  const posts = await settledReviewPosts(cursor, 2);
  assert.equal(posts[1].url.endsWith(`/api/break-glass/${second.id}/review`), true);
});

test('the card shows it is working while a review is being sent and a second r is dropped, and the note goes when the review is done', async () => {
  const [, second] = await twoUses();
  await openAsManager();
  await openCard();
  await expect(page.getByTestId('reviews-working')).toHaveCount(0);
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/review', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await until('the first post is in flight', async () => (await reviewPosts(cursor)).length, 1);
    await page.press('r');
    await expect(page.getByTestId('reviews-working')).toHaveText('Working…');
    await delay(WORKING_FADE_MS);
    const opacity = await page.evaluate(() => Number(getComputedStyle(document.querySelector('[data-testid="reviews-working"]')!).opacity));
    assert.equal(opacity, 1);
    assert.equal((await reviewPosts(cursor)).length, 1);
  } finally {
    await page.releaseHold();
  }
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  await expect(page.getByTestId('reviews-working')).toHaveCount(0);
  assert.equal((await reviewPosts(cursor)).length, 1);
});

test('a second r typed while the list is refreshing after a review posts nothing and never reviews the use the user has not seen highlighted', async () => {
  const [first, second, third] = await threeUses();
  await openAsManager();
  await openCard();
  await page.setFetchRules([{ method: 'GET', urlIncludes: REVIEW_LIST, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await settledReviewPosts(cursor, 1);
    await page.press('r');
    await page.press('f');
    await page.press('u');
  } finally {
    await page.releaseHold();
  }
  await until('rows after the review', shownIds, [second.id, third.id]);
  await reviewWritten();
  await until('highlight after the review', highlightedIds, [second.id]);
  assert.equal((await reviewPosts(cursor, /break-glass\/[^/]+\/review/)).length, 1);
  assert.deepEqual((await pending()).map((entry) => entry.id), [second.id, third.id]);
  assert.notEqual(first.id, second.id);
});

test('keys typed while the reviews list is loading are dropped, post nothing and do not move the day book selection', async () => {
  const [first, second] = await twoUses();
  await openAsManager([{ method: 'GET', urlIncludes: REVIEW_LIST, holdFirst: true, holdUntilReleased: true }]);
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  assert.equal(await page.holdUsed(), false);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'g', 'v']);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await pressSequence(page, ['r', 'j', 'f', 'u']);
  } finally {
    await page.releaseHold();
  }
  await expect(page.getByTestId('reviews-card')).toBeVisible();
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  assert.deepEqual(await highlightedIds(), [first.id]);
  assert.deepEqual(await reviewPosts(cursor, /break-glass/), []);
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  assert.deepEqual((await pending()).map((entry) => entry.id), [first.id, second.id]);
});

test('a held r, the repeats after the first press, posts nothing', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.evalScript(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'r', repeat: true, bubbles: true, cancelable: true }))`);
  await page.evalScript(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'r', repeat: true, bubbles: true, cancelable: true }))`);
  assert.deepEqual(await reviewPosts(cursor, /break-glass/), []);
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  await page.press('r');
  const [posted] = await settledReviewPosts(cursor, 1);
  assert.equal(posted.url.endsWith(`/api/break-glass/${first.id}/review`), true);
});

test('f asks for a note, flags the highlighted use with it and drops the use from the list', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Note for the flag (optional)');
  const cursor = await page.fetchCursor();
  await page.pressText('Not on the schedule');
  assert.deepEqual(await reviewPosts(cursor), []);
  await page.press('Enter');
  const [posted] = await settledReviewPosts(cursor, 1);
  assert.equal(posted.url.endsWith(`/api/break-glass/${first.id}/review`), true);
  assert.deepEqual({ outcome: bodyOf(posted).outcome, note: bodyOf(posted).note }, { outcome: 'flagged', note: 'Not on the schedule' });
  await until('rows after the flag', shownIds, [second.id]);
  await reviewWritten();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Flagged: ${first.user}'s use on ${first.patient}.`);
  assert.equal((await pending()).length, 1);
});

test('f with no note typed flags with no note, and Escape at the note prompt posts nothing and keeps the use listed', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Note for the flag (optional)');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(await reviewPosts(cursor), []);
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Note for the flag (optional)');
  await page.press('Enter');
  const [posted] = await settledReviewPosts(cursor, 1);
  assert.deepEqual({ outcome: bodyOf(posted).outcome, note: bodyOf(posted).note }, { outcome: 'flagged', note: null });
  await until('rows after the flag', shownIds, [second.id]);
  await reviewWritten();
});

test('u undoes the review this card made, brings the use back highlighted and restores the count', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await waitForRailLine('Break-glass reviews 2');
  await openCard();
  await page.press('r');
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  await waitForRailLine('Break-glass reviews 1');
  const cursor = await page.fetchCursor();
  await page.press('u');
  const [undone] = await settledReviewPosts(cursor, 1, UNDO_POST);
  assert.equal(undone.url.endsWith(`/api/break-glass/${first.id}/review/undo`), true);
  assert.deepEqual(Object.keys(bodyOf(undone)), ['idempotency_key']);
  await until('rows after the undo', shownIds, [first.id, second.id]);
  await reviewWritten();
  await until('highlight after the undo', highlightedIds, [first.id]);
  await waitForRailLine('Break-glass reviews 2');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Review undone: ${first.user}'s use on ${first.patient}.`);
  assert.deepEqual((await pending()).map((entry) => entry.id), [first.id, second.id]);
});

test('u undoes the card reviews newest first and never a review this card did not make', async () => {
  const [first, second, third] = await threeUses();
  assert.equal(await reviewAs(third.id), 200);
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('This card has not reviewed anything to undo.');
  assert.deepEqual(await reviewPosts(cursor, /break-glass/), []);
  await page.press('r');
  await until('rows after the first review', shownIds, [second.id]);
  await reviewWritten();
  await page.press('r');
  await until('rows after the second review', shownIds, []);
  await reviewWritten();
  await page.press('u');
  await until('rows after the first undo', shownIds, [second.id]);
  await reviewWritten();
  await page.press('u');
  await until('rows after the second undo', shownIds, [first.id, second.id]);
  await reviewWritten();
  const undone = await settledReviewPosts(cursor, 2, UNDO_POST);
  assert.deepEqual(
    undone.map((entry) => entry.url.split('/').slice(-3)[0]),
    [second.id, first.id],
  );
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('This card has not reviewed anything to undo.');
  assert.equal((await reviewPosts(cursor, UNDO_POST)).length, 2);
  assert.deepEqual((await pending()).map((entry) => entry.id), [first.id, second.id]);
});

test('reviewing a use someone else already reviewed shows the already reviewed sentence and refreshes the list', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  assert.equal(await reviewAs(first.id), 200);
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('That use has already been reviewed.');
  await until('rows after the refusal', shownIds, [second.id]);
  await until('highlight after the refusal', highlightedIds, [second.id]);
});

test('undoing a review that was already undone shows the not reviewed sentence and drops it from what u can undo', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('r');
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  assert.equal(await undoAs(first.id), 200);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('That use is not reviewed, so there is nothing to undo.');
  await until('rows after the refusal', shownIds, [first.id, second.id]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('This card has not reviewed anything to undo.');
});

test('after a review whose list read fails the reviewed use is no longer listed or highlighted, so the next r reviews the use that took its place', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.setFetchRules([LIST_FAILS]);
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Marked reviewed: ${first.user}'s use on ${first.patient}. The list could not be refreshed.`);
  assert.deepEqual(await shownIds(), [second.id]);
  assert.deepEqual(await highlightedIds(), [second.id]);
  await page.press('r');
  const posts = await settledReviewPosts(cursor, 2);
  assert.deepEqual(posts.map(useIdOf), [first.id, second.id]);
});

test('u after a review whose list read failed undoes that review and brings the use back', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.setFetchRules([LIST_FAILS]);
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toContainText('could not be refreshed');
  await page.press('u');
  const [undone] = await settledReviewPosts(cursor, 1, UNDO_POST);
  assert.equal(undone.url.endsWith(`/api/break-glass/${first.id}/review/undo`), true);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Review undone: ${first.user}'s use on ${first.patient}. The list could not be refreshed.`);
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  assert.deepEqual(await highlightedIds(), [first.id]);
});

test('a second u after an undo whose list read failed posts nothing and shows the nothing to undo sentence', async () => {
  const [first] = await twoUses();
  await openAsManager();
  await openCard();
  const cursor = await page.fetchCursor();
  await page.press('r');
  await until('rows after the review', shownIds, (await pending()).map((entry) => entry.id));
  await reviewWritten();
  await page.setFetchRules([LIST_FAILS]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toContainText('Review undone');
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('This card has not reviewed anything to undo.');
  const undone = await reviewPosts(cursor, UNDO_POST);
  assert.deepEqual(undone.map(useIdOf), [first.id]);
});

test('a refused review whose list read fails says only what happened', async () => {
  const [first] = await twoUses();
  await openAsManager();
  await openCard();
  assert.equal(await reviewAs(first.id), 200);
  await page.setFetchRules([LIST_FAILS]);
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('That use has already been reviewed. The list could not be refreshed.');
});

test('a review refused as already reviewed drops that use from the list and moves the highlight even when the list read fails', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  assert.equal(await reviewAs(first.id), 200);
  const cursor = await page.fetchCursor();
  await page.setFetchRules([LIST_FAILS]);
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('That use has already been reviewed. The list could not be refreshed.');
  assert.deepEqual(await shownIds(), [second.id]);
  assert.deepEqual(await highlightedIds(), [second.id]);
  await page.press('r');
  const posts = await settledReviewPosts(cursor, 2);
  assert.deepEqual(posts.map(useIdOf), [first.id, second.id]);
});

test('an undo refused as not reviewed puts the use back in the list and highlights it even when the list read fails', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('r');
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  assert.equal(await undoAs(first.id), 200);
  await page.setFetchRules([LIST_FAILS]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('That use is not reviewed, so there is nothing to undo. The list could not be refreshed.');
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  assert.deepEqual(await highlightedIds(), [first.id]);
});

test('an undo refused as review not today or not the reviewer leaves the list as it was even when the list read fails', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('r');
  await until('rows after the first review', shownIds, [second.id]);
  await reviewWritten();
  await page.press('r');
  await until('rows after the second review', shownIds, []);
  await reviewWritten();
  await page.setFetchRules([LIST_FAILS, refusalStub('POST', '/review/undo', 'review_not_today', 'A review can be undone only on the day it was made.')]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('A review can be undone only on the day it was made. It stays reviewed. The list could not be refreshed.');
  assert.deepEqual(await shownIds(), []);
  await page.setFetchRules([LIST_FAILS, refusalStub('POST', '/review/undo', 'not_the_reviewer', 'Only the person who reviewed it can undo the review.')]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('Only the person who reviewed it can undo the review. The list could not be refreshed.');
  assert.deepEqual(await shownIds(), []);
  assert.notEqual(first.id, second.id);
});

test('a review answered after the card was closed and reopened is applied to the list now shown', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/review', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await until('the post is in flight', async () => (await reviewPosts(cursor)).length, 1);
    await page.press('Escape');
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await openCard();
    await until('rows listed on reopening', shownIds, [first.id, second.id]);
  } finally {
    await page.releaseHold();
  }
  await settledReviewPosts(cursor, 1);
  await until('rows after the late answer', shownIds, [second.id]);
  assert.deepEqual((await pending()).map((entry) => entry.id), [second.id]);
});

async function signInAsNextReviewer(listedForNextUser: BreakglassReviewPayload[], enter: () => Promise<void>, opensCard = true): Promise<void> {
  const frontDesk = await permissionsOf(await sessionFor(DEMO_USERS.frontDesk));
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/permissions', respond: { body: { ...frontDesk, held: [...frontDesk.held, 'breakglass.review'] } } },
    { method: 'GET', urlIncludes: REVIEW_LIST, respond: { body: listedForNextUser } },
  ]);
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  await enter();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  assert.equal((session.body as SessionPayload).user_id, DEMO_USERS.stockFrontDesk);
  if (opensCard) await openCard();
}

const TOAST_LOG = 'globalThis.__toastLog';

async function recordToasts(): Promise<void> {
  await page.evalScript(`(() => {
    ${TOAST_LOG} = [];
    const note = () => {
      const node = document.querySelector('[data-testid="registration-toast"]');
      const text = node === null ? null : node.textContent.trim();
      if (text !== null && ${TOAST_LOG}[${TOAST_LOG}.length - 1] !== text) ${TOAST_LOG}.push(text);
    };
    new MutationObserver(note).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  })()`);
}

async function toastsSeen(): Promise<string[]> {
  return (await page.evalScript(TOAST_LOG)).result as string[];
}

async function expectOnlyTheNothingToUndoToast(): Promise<void> {
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText(NOTHING_TO_UNDO_SENTENCE);
  assert.deepEqual(await toastsSeen(), [NOTHING_TO_UNDO_SENTENCE]);
}

test('after a sign-out the next reviewer opens a card that lists their own uses, has nothing to undo and shows no toast', async () => {
  const [, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('r');
  await until('rows after the review', shownIds, [second.id]);
  await reviewWritten();
  const listed = (await pending()).filter((entry) => entry.id === second.id);
  await page.press('Escape');
  await expect(page.getByTestId('reviews-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
  await signInAsNextReviewer(listed, () => page.press('Enter'));
  await recordToasts();
  await until('rows the next user opened', shownIds, [second.id]);
  await expectOnlyTheNothingToUndoToast();
  assert.deepEqual(await shownIds(), [second.id]);
});

test('a refused review for your own use shows the own use sentence and leaves the use listed', async () => {
  const [first, second] = await twoUses();
  await openAsManager([refusalStub('POST', '/review', 'own_use', 'You cannot review your own break-glass use.')]);
  await openCard();
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('You cannot review your own break-glass use. Another reviewer has to.');
  assert.deepEqual(await shownIds(), [first.id, second.id]);
  assert.deepEqual(await highlightedIds(), [first.id]);
});

test('a refused undo shows the review not today sentence and then the not the reviewer sentence, each dropping that review from what u can undo', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.press('r');
  await until('rows after the first review', shownIds, [second.id]);
  await reviewWritten();
  await page.press('r');
  await until('rows after the second review', shownIds, []);
  await reviewWritten();
  await page.setFetchRules([refusalStub('POST', '/review/undo', 'review_not_today', 'A review can be undone only on the day it was made.')]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('A review can be undone only on the day it was made. It stays reviewed.');
  await page.setFetchRules([refusalStub('POST', '/review/undo', 'not_the_reviewer', 'Only the person who reviewed it can undo the review.')]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('Only the person who reviewed it can undo the review.');
  await page.setFetchRules([]);
  await page.press('u');
  await expect(page.getByTestId('registration-toast')).toHaveText('This card has not reviewed anything to undo.');
  assert.equal((await pending()).length, 0);
  assert.notEqual(first.id, second.id);
});

test('a use the server marks overdue shows the Overdue word and a use it does not mark shows none', async () => {
  const [first, second] = await twoUses();
  const listed = await pending();
  const marked = listed.map((entry) => ({ ...entry, overdue: entry.id === first.id }));
  await openAsManager([{ method: 'GET', urlIncludes: REVIEW_LIST, respond: { body: marked } }]);
  await openCard();
  const flags = await page.evalScript(
    `[...document.querySelectorAll('[data-testid="review-row"]')].map((node) => [node.dataset.useId, node.dataset.overdue, node.querySelector('[data-field="overdue"]')?.textContent ?? null])`,
  );
  assert.deepEqual(flags.result, [
    [first.id, 'true', 'Overdue'],
    [second.id, 'false', null],
  ]);
});

test('the rail shows pending and overdue counts from the permissions payload, labels g v the same, and drops the line after the last review', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await waitForRailLine('Break-glass reviews 2');
  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-row-goto.reviews')).toContainText('Break-glass reviews 2');
  await page.press('Escape');
  await page.press('Escape');
  await openCard();
  await page.press('r');
  await waitForRailLine('Break-glass reviews 1');
  await reviewWritten();
  await page.press('r');
  await waitForRailLine(null);
  assert.notEqual(first.id, second.id);
});

test('the rail line and the g v label name the overdue count when the payload has one', async () => {
  await twoUses();
  const payload = await permissionsOf(await managerCookie());
  const stubbed: PermissionsPayload = { ...payload, pending_break_glass_reviews: 2, overdue_break_glass_reviews: 1 };
  await openAsManager([{ method: 'GET', urlIncludes: '/api/permissions', respond: { body: stubbed } }]);
  await waitForRailLine('Break-glass reviews 2 · 1 overdue');
  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-row-goto.reviews')).toContainText('Break-glass reviews 2 · 1 overdue');
});

it('clicking the rail line opens the reviews card', async () => {
  const [first, second] = await twoUses();
  try {
    await openDayBook(page, DEMO_USERS.manager);
    await expect(page.getByTestId('reviews-line')).toHaveText('Break-glass reviews 2');
    await page.getByTestId('reviews-line').click();
    await expect(page.getByTestId('reviews-card')).toBeVisible();
    assert.deepEqual(await shownIds(), [first.id, second.id]);
  } finally {
    await clearPending();
  }
});

test('the rail drops the reviews line for a user who does not hold the review permission even when the server counts uses', async () => {
  await twoUses();
  await openAsManager([{ method: 'GET', urlIncludes: '/api/permissions', dropHeldPermission: 'breakglass.review' }]);
  await pressSequence(page, ['Control+Space', 'g']);
  const row = page.getByTestId('menu-row-goto.reviews');
  await expect(row).toContainText('Break-glass reviews 2');
  await expect(row).toHaveClass(/dimmed/);
  await expect(page.getByTestId('reviews-line')).toHaveCount(0);
});

it('pointer variant: clicking the rail line while a ledger read is still unanswered leaves only the reviews card open when the ledger read lands', async () => {
  await twoUses();
  try {
    await openDayBook(page, DEMO_USERS.manager);
    const patient = await patientWithCompleted([]);
    await makeCurrent(patient.patient_id);
    await expect(page.getByTestId('reviews-line')).toHaveText('Break-glass reviews 2');
    const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
    await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.getByTestId('reviews-line').click();
    await expect(page.getByTestId('reviews-card')).toBeVisible();
    await page.releaseHold();
    await until('the held ledger read finished', async () => (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes(ledgerPath) && entry.done).length, 1);
    await page.evalScript('new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await expect(page.getByTestId('reviews-card')).toBeVisible();
  } finally {
    await page.releaseHold();
    await clearPending();
  }
});

async function openReviewsFromKeyList(): Promise<void> {
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), 'Break-glass reviews');
  await expect(page.getByTestId('key-binding').first()).toHaveAttribute('data-path', 'g v');
  await page.press('Enter');
}

async function reviewsReadCount(cursor: number, doneOnly = false): Promise<number> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes(REVIEW_LIST) && (!doneOnly || entry.done)).length;
}

it('pointer variant: a reviews read that lands after the close button closed the card leaves it closed and shows no toast', async () => {
  await twoUses();
  try {
    await openDayBook(page, DEMO_USERS.manager);
    await openCard();
    await page.setFetchRules([{ method: 'GET', urlIncludes: REVIEW_LIST, holdFirst: true, holdUntilReleased: true }]);
    const cursor = await page.fetchCursor();
    await openReviewsFromKeyList();
    await until('the held reviews read started', () => reviewsReadCount(cursor), 1);
    await page.locator('[data-testid="reviews-card"] .close').click();
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await page.releaseHold();
    await until('the held reviews read settled', () => reviewsReadCount(cursor, true), 1);
    await delay(200);
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
    await clearPending();
  }
});

it('pointer variant: a failed reviews read that lands after the close button closed the card leaves it closed and shows no toast', async () => {
  await twoUses();
  try {
    await openDayBook(page, DEMO_USERS.manager);
    await openCard();
    await page.setFetchRules([{ ...LIST_FAILS, holdFirst: true, holdUntilReleased: true }]);
    const cursor = await page.fetchCursor();
    await openReviewsFromKeyList();
    await until('the held reviews read started', () => reviewsReadCount(cursor), 1);
    await page.locator('[data-testid="reviews-card"] .close').click();
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await page.releaseHold();
    await until('the held reviews read settled', () => reviewsReadCount(cursor, true), 1);
    await delay(200);
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
    await clearPending();
  }
});

test('a review post is refused while the open reviews card re-reads, and works once the read has answered', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.setFetchRules([{ method: 'GET', urlIncludes: REVIEW_LIST, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await openReviewsFromKeyList();
    await until('the reload started', () => reviewsReadCount(cursor), 1);
    const during = await page.fetchCursor();
    await page.evalScript(`window.location.hash = '#menu=reviews.review'`);
    await delay(100);
    for (const key of ['r', 'f', 'u']) {
      await page.press(key);
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
    }
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    assert.deepEqual(await reviewPosts(during, /break-glass/), []);
    await page.releaseHold();
    await until('the reload settled', () => reviewsReadCount(cursor, true), 1);
    await page.press('r');
    const [posted] = await settledReviewPosts(during, 1);
    assert.equal(posted.url.endsWith(`/api/break-glass/${first.id}/review`), true);
    await until('rows after the review', shownIds, [second.id]);
  } finally {
    await page.evalScript(`history.replaceState(null, '', window.location.pathname + window.location.search)`).catch(() => undefined);
    await page.releaseHold();
  }
});

test('an old review post that settles while a flag prompt is open on the reopened card does not clear working on the new post', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/review', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await until('the first post is in flight', async () => (await reviewPosts(cursor)).length, 1);
    await page.press('Escape');
    await expect(page.getByTestId('reviews-card')).toHaveCount(0);
    await openCard();
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Note for the flag (optional)');
    await expect(page.getByTestId('reviews-working')).toHaveCount(1);
    await page.releaseHold();
    await settledReviewPosts(cursor, 1);
    await until('rows after the late review', shownIds, [second.id]);
    await expect(page.getByTestId('reviews-working')).toHaveCount(1);
    await expect(page.getByTestId('menu-title')).toHaveText('Note for the flag (optional)');
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await expect(page.getByTestId('reviews-working')).toHaveCount(0);
    assert.notEqual(first.id, second.id);
  } finally {
    await page.releaseHold();
  }
});

test('a 401 on the list re-read keeps Marked reviewed', async () => {
  const [first, second] = await twoUses();
  await openAsManager();
  await openCard();
  await page.evalScript('globalThis.__pkReviewsBefore401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: REVIEW_LIST, respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/permissions', respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    const posts = await settledReviewPosts(cursor, 1);
    assert.equal(posts.length, 1);
    await until('list re-read settled', () => reviewsReadCount(cursor, true), 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Marked reviewed: ${first.user}'s use on ${first.patient}. The list could not be refreshed.`,
    );
    await expect(page.getByTestId('reviews-card')).toBeVisible();
    await expect(demoRole(page, 'Office manager')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkReviewsBefore401 === true')).result, true);
    assert.deepEqual(await shownIds(), [second.id]);
    assert.equal((await reviewPosts(cursor)).length, 1);
    assert.deepEqual((await pending()).map((entry) => entry.id), [second.id]);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a refused review whose list re-read answers 401 signs out', async () => {
  const [first] = await twoUses();
  await openAsManager();
  await openCard();
  assert.equal(await reviewAs(first.id), 200);
  await page.evalScript('globalThis.__pkRefusedReviewList401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: REVIEW_LIST, holdFirst: true, holdUntilReleased: true, respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    const posts = await settledReviewPosts(cursor, 1);
    assert.equal(posts.length, 1);
    assert.equal(posts[0].status, 409);
    await until('list re-read started', () => reviewsReadCount(cursor), 1);
    assert.equal((await reviewPosts(cursor)).length, 1);
    await page.releaseHold();
    await expect(demoRole(page, 'Office manager')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkRefusedReviewList401 === true')).result, false);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]);
  }
});

test('a refused review whose counts read answers 401 signs out', async () => {
  const [first] = await twoUses();
  await openAsManager();
  await openCard();
  assert.equal(await reviewAs(first.id), 200);
  await page.evalScript('globalThis.__pkRefusedReviewCounts401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/permissions', holdFirst: true, holdUntilReleased: true, respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    const posts = await settledReviewPosts(cursor, 1);
    assert.equal(posts.length, 1);
    assert.equal(posts[0].status, 409);
    await until('list re-read settled', () => reviewsReadCount(cursor, true), 1);
    await until(
      'counts read started',
      async () => (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes('/api/permissions')).length,
      1,
    );
    assert.equal((await reviewPosts(cursor)).length, 1);
    await page.releaseHold();
    await expect(demoRole(page, 'Office manager')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkRefusedReviewCounts401 === true')).result, false);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]);
  }
});
