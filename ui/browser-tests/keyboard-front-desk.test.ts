import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { DayBookPayload, PeopleMatchPayload } from '../src/lib/api/types.ts';
import { shiftDate, todayIn } from '../src/lib/time.ts';
import { weekDates } from '../src/lib/views.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { pageJson, settleAndUndo, signIn } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, highlightedOpening, landedVisit, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused, untilRequestsSettle, visitAllowing, visitCard, visitNamed } from './keyboard.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-keyboard-front-desk', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function findPatient(name: string): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

async function actOnVisit(name: string, action: string): Promise<void> {
  await expect(page.getByTestId('panel-name')).toHaveText(name);
  await pressSequence(page, ['Control+Space', 'a', action]);
}

test('the front desk finds a patient and jumps to their next visit without touching a pointer', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const date = shiftDate(todayIn(book.timezone), 1);
  const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(book.office_id)}&date=${date}`);
  assert.equal(response.status, 200);
  let person: PeopleMatchPayload | undefined;
  for (const visit of (response.body as DayBookPayload).appointments) {
    if (visit.status === 'cancelled' || visit.status === 'no_show') continue;
    const people = await pageJson(page, `/api/people?q=${encodeURIComponent(visit.patient_name)}`);
    person = (people.body as PeopleMatchPayload[]).find((match) =>
      match.patient_id === visit.patient_id && match.next_visit?.date === date && match.next_visit.office_id === book.office_id,
    );
    if (person) break;
  }
  assert.ok(person?.next_visit, 'no patient with a next visit after the office day');
  await page.startKeyboardOnly();
  await findPatient(person.display_name);
  await expect(page.getByTestId('menu-row-patient.next')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', person.next_visit.date);
  await expect(page.getByTestId('panel-name')).toHaveText(person.display_name);
  const selected = (await liveBook(page)).appointments.find((visit) => visit.appointment_id === person.next_visit?.appointment_id);
  assert.ok(selected);
  await expect(visitCard(page, selected)).toHaveAttribute('aria-pressed', 'true');
});

test('the front desk books an existing patient from an appointment type without touching a pointer', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await findPatient('Ashdown');
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('r');
  await expect(page.getByTestId('menu-row-preferred')).toContainText('Hannah Brooks');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const opening = await highlightedOpening(page);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
  await landedVisit(page, booked.appointment_id, opening);
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked Wren Ashdown.');
  await expect(page.getByTestId('panel-name')).toHaveText('Wren Ashdown');
  await expect(page.getByRole('button', { name: /^Wren Ashdown,/ })).toHaveAttribute('aria-pressed', 'true');
});

test('the front desk reschedules a visit into a listed opening without touching a pointer', async () => {
  await signIn(page);
  const visit = await visitNamed(page, 'Amara Castellanos', 'reschedule');
  const card = visitCard(page, visit);
  const before = await card.attribute('aria-label');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'm');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  const opening = await highlightedOpening(page);
  await page.press('Enter');
  await landedVisit(page, visit.appointment_id, opening);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Rescheduled ${visit.patient_name}.`);
  await card.matches(`result.found && result.node.getAttribute('aria-label') !== ${JSON.stringify(before ?? '')}`);
});

test('the front desk cancels a visit after the confirmation without touching a pointer', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'cancel');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'x');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${visit.patient_name} at`);
  await expect(page.getByTestId('menu-row-confirm')).toContainText('Moves to Unscheduled, history kept.');
  await page.press('Enter');
  await expect(visitCard(page, visit)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${visit.patient_name}`);
  await page.press('n');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toContainText('moved to Unscheduled');
});

test('the front desk records a confirmation without touching a pointer', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'confirm');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'c');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: ${visit.patient_name}`);
  await visitCard(page, visit).matches("result.found && /, Confirmed/.test(result.node.getAttribute('aria-label'))");
});

test('the front desk marks a visit arrived without touching a pointer', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'r');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
});

test('the front desk checks a visit out without touching a pointer', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'seated');
  assert.equal(visit.status, 'scheduled');
  assert.equal(visit.flow, 'seated');
  assert.equal(visit.allowed_actions.includes('reschedule'), true);
  await expect(visitCard(page, visit)).toContainText('In chair');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'o');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();
  await expect(visitCard(page, visit)).toContainText('Checked out');
  await expect(visitCard(page, visit)).toHaveClass(/checked-out/);
  await untilRequestsSettle(page);
  const afterCheckOut = (await liveBook(page)).appointments.find(
    (entry) => entry.appointment_id === visit.appointment_id,
  );
  assert.ok(afterCheckOut);
  assert.equal(afterCheckOut.status, 'completed');
  assert.equal(afterCheckOut.flow, 'checked_out');
  assert.equal(afterCheckOut.allowed_actions.includes('reschedule'), false);
  await pressSequence(page, ['Control+Space', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment');
  await expect(page.getByTestId('menu-row-appointment.reschedule')).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-appointment.reschedule')).toHaveText('Not allowed for this visit now');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();
  await page.pressUndo();
  await expect(visitCard(page, visit)).toContainText('In chair');
  await expect(visitCard(page, visit)).not.toContainText('Checked out');
  await untilRequestsSettle(page);
  const afterUndo = (await liveBook(page)).appointments.find(
    (entry) => entry.appointment_id === visit.appointment_id,
  );
  assert.ok(afterUndo);
  assert.equal(afterUndo.status, 'scheduled');
  assert.equal(afterUndo.flow, 'seated');
  assert.equal(afterUndo.allowed_actions.includes('reschedule'), true);
  await pressSequence(page, ['Control+Space', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment');
  await page.getByTestId('menu-row-appointment.reschedule').matches("result.found && !result.node.hasAttribute('disabled')");
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
});

test('a visit action the network drops shows a sentence and no code', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'confirm');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const confirmPath = `/api/appointments/${visit.appointment_id}/confirm`;
  await page.setFetchRules([{ method: 'POST', urlIncludes: confirmPath, failRequest: true }]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'c');
    await expect(page.getByTestId('appointment-toast')).toHaveText(
      'The server did not answer. If you were saving something, check it before trying again.',
    );
    const posts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes(confirmPath));
    assert.equal(posts.length, 1);
    const pageText = String((await page.evalScript('document.body.innerText')).result ?? '');
    assert.equal(/request_failed|internal/.test(pageText), false);
  } finally {
    await page.setFetchRules([]);
  }
});

const LOAD_BOOK_FAILURE = 'The day book could not be loaded.';
const STALE_BOOK_NOTICE =
  'The day book could not be read again, so what it shows may be out of date.';

async function activateRetry(): Promise<void> {
  for (let step = 0; step < 80; step += 1) {
    const onRetry = await page.evaluate(() => {
      const active = document.activeElement;
      return active instanceof HTMLButtonElement && active.textContent?.trim() === 'Retry' && active.closest('[role="alert"]') !== null;
    });
    if (onRetry) {
      await page.press('Enter');
      return;
    }
    await page.press('Tab');
  }
  throw new Error('Tab never reached the Retry button');
}

test('a visit action whose re-read fails keeps its toast and says the book is out of date', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'r');
    const posted = await waitForFetch(page, cursor, arrivePath, 'POST');
    assert.equal(posted.status, 200);
    const reread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(reread.status, 500);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
    await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();
    await expect(visitCard(page, visit)).toBeVisible();
    const posts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes(arrivePath));
    assert.equal(posts.length, 1);
    await page.setFetchRules([]);
    await activateRetry();
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  } finally {
    await page.setFetchRules([]);
  }
});

test('an undo whose re-read fails says Undone and marks the book out of date', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'r');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await untilRequestsSettle(page);
  const undoPath = `/api/appointments/${visit.appointment_id}/undo`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.pressUndo();
    const undone = await waitForFetch(page, cursor, undoPath, 'POST');
    assert.equal(undone.status, 200);
    const reread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(reread.status, 500);
    await expect(page.getByTestId('appointment-toast')).toHaveText('Undone.');
    await expect(page.getByTestId('appointment-toast-undo')).toHaveCount(0);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await expect(visitCard(page, visit)).toBeVisible();
    await page.setFetchRules([]);
    await activateRetry();
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(visitCard(page, visit)).not.toContainText(/Waiting/);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a 401 on the re-read keeps the confirmation and the next key signs out', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'confirm');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const confirmPath = `/api/appointments/${visit.appointment_id}/confirm`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: { status: 401, body: { error: 'unauthorized', message: null } } },
  ]);
  await page.evalScript('globalThis.__beforeLate401 = true');
  const cursor = await page.fetchCursor();
  let eventId: string | null = null;
  try {
    await actOnVisit(visit.patient_name, 'c');
    const posted = await waitForFetch(page, cursor, confirmPath, 'POST');
    assert.equal(posted.status, 200);
    eventId = (JSON.parse(posted.responseBody) as { event_id: string }).event_id;
    const reread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(reread.status, 401);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: ${visit.patient_name}`);
    await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await expect(demoRole(page, 'Front desk')).toHaveCount(0);
    await expect(visitCard(page, visit)).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__beforeLate401 === true')).result, true);
    const token = await page.sessionCookie();
    const deleted = await page.request('/api/session', {
      method: 'DELETE',
      headers: { cookie: `session=${token}` },
    });
    assert.equal(deleted.status, 204);
    await page.setFetchRules([]);
    await page.press(']');
    await expect(demoRole(page, 'Front desk')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__beforeLate401 === true')).result, false);
  } finally {
    await page.setFetchRules([]);
    if (eventId !== null) {
      const fresh = await page.signInAs(DEMO_USERS.frontDesk);
      const undone = await page.request(`/api/appointments/${visit.appointment_id}/undo`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', cookie: `session=${fresh}` },
        body: JSON.stringify({ event_id: eventId }),
      });
      assert.equal(undone.status, 200);
    }
  }
});

test('repeating a visit action after a failed re-read shows the server refusal, keeps the notice, and writes nothing more', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'r');
    const firstPost = await waitForFetch(page, cursor, arrivePath, 'POST');
    assert.equal(firstPost.status, 200);
    const firstEventId = (JSON.parse(firstPost.responseBody) as { event_id: string }).event_id;
    const reread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(reread.status, 500);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    const secondCursor = await page.fetchCursor();
    await actOnVisit(visit.patient_name, 'r');
    const secondPost = await waitForFetch(page, secondCursor, arrivePath, 'POST');
    assert.equal(secondPost.status, 409);
    await expect(page.getByTestId('appointment-toast')).toHaveText('That step is already recorded.');
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    const posts = (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes(arrivePath));
    assert.equal(posts.length, 2);
    await page.setFetchRules([]);
    await activateRetry();
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
    const updated = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
    assert.ok(updated);
    assert.equal(updated.flow, 'arrived');
    assert.equal(updated.undo?.event_id, firstEventId);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a later successful re-read clears the out-of-date notice', async () => {
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find(
    (entry) =>
      entry.status !== 'cancelled' &&
      entry.flow === null &&
      entry.allowed_actions.includes('confirm') &&
      entry.allowed_actions.includes('arrive'),
  );
  assert.ok(visit, 'no visit allowing confirm and arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const confirmPath = `/api/appointments/${visit.appointment_id}/confirm`;
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const firstCursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'c');
    const confirmed = await waitForFetch(page, firstCursor, confirmPath, 'POST');
    assert.equal(confirmed.status, 200);
    const failedReread = await waitForFetch(page, firstCursor, '/api/day-book?', 'GET');
    assert.equal(failedReread.status, 500);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await page.setFetchRules([]);
    const secondCursor = await page.fetchCursor();
    await actOnVisit(visit.patient_name, 'r');
    const arrived = await waitForFetch(page, secondCursor, arrivePath, 'POST');
    assert.equal(arrived.status, 200);
    const okReread = await waitForFetch(page, secondCursor, '/api/day-book?', 'GET');
    assert.equal(okReread.status, 200);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await visitCard(page, visit).matches("result.found && /, Confirmed/.test(result.node.getAttribute('aria-label'))");
    await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  } finally {
    await page.setFetchRules([]);
  }
});

test('the out-of-date notice does not follow the user into the week view and returns with the day', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'r');
    const posted = await waitForFetch(page, cursor, arrivePath, 'POST');
    assert.equal(posted.status, 200);
    const failedReread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(failedReread.status, 500);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await page.setFetchRules([]);
    const weekCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'v', 'w']);
    await expect(page.getByTestId('week-view')).toBeVisible();
    await untilRequestsSettle(page);
    const weekReads = (await page.fetchLog())
      .slice(weekCursor)
      .filter((entry) => entry.method === 'GET' && entry.url.includes('/api/day-book?'));
    assert.equal(weekReads.length, 7);
    assert.equal(weekReads.every((entry) => entry.status === 200), true);
    await expect(page.getByRole('alert')).toHaveCount(0);
    const dayCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'v', 'w']);
    await expect(visitCard(page, visit)).toBeVisible();
    await untilRequestsSettle(page);
    const dayReads = (await page.fetchLog())
      .slice(dayCursor)
      .filter((entry) => entry.method === 'GET' && entry.url.includes('/api/day-book?'));
    assert.equal(dayReads.length, 0);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await activateRetry();
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  } finally {
    await page.setFetchRules([]);
  }
});

test("an undo's successful re-read does not clear a week read's failure notice", async () => {
  await signIn(page);
  const book = await liveBook(page);
  const failedDay = weekDates(book.date).find((day) => day !== book.date);
  assert.ok(failedDay, 'no other day in the week');
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await actOnVisit(visit.patient_name, 'r');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await untilRequestsSettle(page);
  await page.setFetchRules([
    { method: 'GET', urlIncludes: `date=${failedDay}`, respond: internalError() },
  ]);
  const weekCursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'v', 'w']);
    await expect(page.getByTestId('week-view')).toBeVisible();
    const failedRead = await waitForFetch(page, weekCursor, `date=${failedDay}`, 'GET');
    assert.equal(failedRead.status, 500);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveText(`${LOAD_BOOK_FAILURE} Retry`);
    const undoCursor = await page.fetchCursor();
    await page.pressUndo();
    const undone = await waitForFetch(page, undoCursor, `/api/appointments/${visit.appointment_id}/undo`, 'POST');
    assert.equal(undone.status, 200);
    const reread = await waitForFetch(page, undoCursor, `date=${book.date}`, 'GET');
    assert.equal(reread.status, 200);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveText(`${LOAD_BOOK_FAILURE} Retry`);
    await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
  }
});

function cardById(appointmentId: string) {
  return page.locator(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`);
}

function bookCardIds(book: DayBookPayload): string[] {
  return book.appointments
    .filter((entry) => entry.status !== 'cancelled')
    .map((entry) => entry.appointment_id)
    .sort();
}

async function gridCardIds(): Promise<string[]> {
  const data = await page.evalScript(
    `Array.from(document.querySelectorAll('[data-testid="appointment-card"]'), (node) => node.dataset.appointmentId ?? '').sort()`,
  );
  return data.result as string[];
}

async function staleDayThenLoadedNextDay() {
  await signIn(page);
  const originalBook = await liveBook(page);
  const originalDate = originalBook.date;
  const nextDate = shiftDate(originalDate, 1);
  const originalIds = bookCardIds(originalBook);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  await actOnVisit(visit.patient_name, 'r');
  const posted = await waitForFetch(page, cursor, arrivePath, 'POST');
  assert.equal(posted.status, 200);
  const failedReread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
  assert.equal(failedReread.status, 500);
  await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
  await page.setFetchRules([]);
  const nextCursor = await page.fetchCursor();
  await page.press(']');
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextDate);
  const nextRead = await waitForFetch(page, nextCursor, `date=${nextDate}`, 'GET');
  assert.equal(nextRead.status, 200);
  await untilRequestsSettle(page);
  await expect(page.getByRole('alert')).toHaveCount(0);
  const nextBook = await liveBook(page);
  assert.equal(nextBook.date, nextDate);
  const nextIds = bookCardIds(nextBook);
  assert.equal(nextIds.includes(visit.appointment_id), false);
  const nextVisit = nextBook.appointments.find((entry) => entry.status !== 'cancelled') ?? null;
  if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
  else await expect(page.getByTestId('closed-day')).toBeVisible();
  assert.deepEqual(await gridCardIds(), nextIds);
  return { originalDate, nextDate, originalIds, nextIds, nextVisit, visit };
}

test('changing the day drops the out-of-date notice and coming back shows it again while that day is still unread', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const originalDate = book.date;
  const nextDate = shiftDate(originalDate, 1);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/day-book?', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'r');
    const posted = await waitForFetch(page, cursor, arrivePath, 'POST');
    assert.equal(posted.status, 200);
    const failedReread = await waitForFetch(page, cursor, '/api/day-book?', 'GET');
    assert.equal(failedReread.status, 500);
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await page.setFetchRules([
      {
        method: 'GET',
        urlIncludes: `date=${nextDate}`,
        holdFirst: true,
        holdUntilReleased: true,
        respond: internalError(),
      },
    ]);
    const nextCursor = await page.fetchCursor();
    await page.press(']');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextDate);
    await page.waitUntilAll(['globalThis.__abHoldUsed === true'], 'next day read held');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(cardById(visit.appointment_id)).toBeVisible();
    await page.releaseHold();
    const nextRead = await waitForFetch(page, nextCursor, `date=${nextDate}`, 'GET');
    assert.equal(nextRead.status, 500);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveText(`${LOAD_BOOK_FAILURE} Retry`);
    await page.setFetchRules([
      { method: 'GET', urlIncludes: `date=${originalDate}`, holdFirst: true, holdUntilReleased: true },
    ]);
    const backCursor = await page.fetchCursor();
    await page.press('[');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', originalDate);
    await page.waitUntilAll(['globalThis.__abHoldUsed === true'], 'original day read held');
    await expect(page.getByRole('alert')).toHaveText(`${STALE_BOOK_NOTICE} Retry`);
    await expect(cardById(visit.appointment_id)).toBeVisible();
    await page.releaseHold();
    const backRead = await waitForFetch(page, backCursor, `date=${originalDate}`, 'GET');
    assert.equal(backRead.status, 200);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(cardById(visit.appointment_id)).toContainText(/Waiting · \d+m/);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('returning to a stale day while another day is shown hides the out-of-date notice and shows the load failure if the read fails', async () => {
  try {
    const { originalDate, nextIds, nextVisit, visit } = await staleDayThenLoadedNextDay();
    await page.setFetchRules([
      {
        method: 'GET',
        urlIncludes: `date=${originalDate}`,
        holdFirst: true,
        holdUntilReleased: true,
        respond: internalError(),
      },
    ]);
    const backCursor = await page.fetchCursor();
    await page.press('[');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', originalDate);
    await page.waitUntilAll(['globalThis.__abHoldUsed === true'], 'original day read held');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(cardById(visit.appointment_id)).toHaveCount(0);
    if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
    else await expect(page.getByTestId('closed-day')).toBeVisible();
    assert.deepEqual(await gridCardIds(), nextIds);
    await page.releaseHold();
    const failedBack = await waitForFetch(page, backCursor, `date=${originalDate}`, 'GET');
    assert.equal(failedBack.status, 500);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveText(`${LOAD_BOOK_FAILURE} Retry`);
    await expect(cardById(visit.appointment_id)).toHaveCount(0);
    if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
    else await expect(page.getByTestId('closed-day')).toBeVisible();
    assert.deepEqual(await gridCardIds(), nextIds);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('returning to a stale day while another day is shown hides the out-of-date notice and clears stale state when the read succeeds', async () => {
  try {
    const { originalDate, originalIds, nextIds, nextVisit, visit } = await staleDayThenLoadedNextDay();
    await page.setFetchRules([
      { method: 'GET', urlIncludes: `date=${originalDate}`, holdFirst: true, holdUntilReleased: true },
    ]);
    const backCursor = await page.fetchCursor();
    await page.press('[');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', originalDate);
    await page.waitUntilAll(['globalThis.__abHoldUsed === true'], 'original day read held');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(cardById(visit.appointment_id)).toHaveCount(0);
    if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
    else await expect(page.getByTestId('closed-day')).toBeVisible();
    assert.deepEqual(await gridCardIds(), nextIds);
    await page.releaseHold();
    const okBack = await waitForFetch(page, backCursor, `date=${originalDate}`, 'GET');
    assert.equal(okBack.status, 200);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await expect(cardById(visit.appointment_id)).toContainText(/Waiting · \d+m/);
    assert.deepEqual(await gridCardIds(), originalIds);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

function pointerTest(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    const cursor = await page.fetchCursor();
    const problems: unknown[] = [];
    for (const step of [() => guard(page, name, run), () => undoWrites(page, cursor), () => settleAndUndo(page, [])]) {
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
  });
}

pointerTest('a date changed with the pointer while a re-read is still out never marks the new day out of date', async () => {
  await signIn(page);
  const originalBook = await liveBook(page);
  const originalDate = originalBook.date;
  const nextDate = shiftDate(originalDate, 1);
  const visit = await visitAllowing(page, 'arrive');
  await selectVisitWithKeys(page, visit);
  const arrivePath = `/api/appointments/${visit.appointment_id}/arrive`;
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: `date=${originalDate}`,
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await actOnVisit(visit.patient_name, 'r');
    const posted = await waitForFetch(page, cursor, arrivePath, 'POST');
    assert.equal(posted.status, 200);
    await page.waitUntilAll(['globalThis.__abHoldUsed === true'], 'original day re-read held');
    const nextCursor = await page.fetchCursor();
    await page.getByRole('button', { name: 'Next day', exact: true }).click();
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextDate);
    const nextRead = await waitForFetch(page, nextCursor, `date=${nextDate}`, 'GET');
    assert.equal(nextRead.status, 200);
    await page.waitUntilAll(
      [`(globalThis.__abFetchLog || []).slice(${nextCursor}).every((entry) => entry.done)`],
      'next day requests to settle',
    );
    const nextBook = await liveBook(page);
    assert.equal(nextBook.date, nextDate);
    const nextIds = bookCardIds(nextBook);
    assert.equal(nextIds.includes(visit.appointment_id), false);
    const nextVisit = nextBook.appointments.find((entry) => entry.status !== 'cancelled') ?? null;
    if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
    else await expect(page.getByTestId('closed-day')).toBeVisible();
    await page.releaseHold();
    const failedReread = await waitForFetch(page, cursor, `date=${originalDate}`, 'GET');
    assert.equal(failedReread.status, 500);
    await untilRequestsSettle(page);
    await expect(page.getByRole('alert')).toHaveCount(0);
    if (nextVisit !== null) await expect(cardById(nextVisit.appointment_id)).toBeVisible();
    else await expect(page.getByTestId('closed-day')).toBeVisible();
    await expect(cardById(visit.appointment_id)).toHaveCount(0);
    assert.deepEqual(await gridCardIds(), nextIds);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});
