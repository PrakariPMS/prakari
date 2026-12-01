import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, commandIdsOf, delay, openChartAsClinician, openMarisolAsClinician, pageJson, signIn } from './chart.ts';
import { bindKeyboardTests, liveBook, runKeyboardTest, pressSequence, selectVisitWithKeys, typeIntoFocused, untilRequestsSettle, visitAllowing, visitCard } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-undo', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const TOAST_EXPIRY_MS = 6_500;

async function visitNow(visit: AppointmentPayload): Promise<AppointmentPayload> {
  const found = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === visit.appointment_id);
  assert.ok(found, `visit ${visit.appointment_id} is gone`);
  return found;
}

async function arrive(visit: AppointmentPayload): Promise<void> {
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'r']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
}

async function visitBackTo(visit: AppointmentPayload): Promise<void> {
  await expect(visitCard(page, visit)).not.toContainText(/Waiting/);
  const now = await visitNow(visit);
  assert.equal(now.flow, visit.flow);
  assert.deepEqual(now.allowed_actions, visit.allowed_actions);
}

async function enterLine(line: string, preview: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await untilRequestsSettle(page);
}

test('Ctrl-Z undoes an arrival on the day book and the visit is back to its earlier state', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await expect(page.getByTestId('appointment-toast-undo')).toContainText('Ctrl+Z Undo');
  await page.pressUndo();
  await visitBackTo(visit);
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
});

test('Ctrl-Z still undoes the arrival after Esc dismissed the toast', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await page.press('Escape');
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  await page.pressUndo();
  await visitBackTo(visit);
});

async function undoPosts(cursor: number): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((item) => item.method === 'POST' && (item.url.endsWith('/undo') || item.requestBody.includes('"undo"')))
    .map((item) => item.url);
}

async function assertNoUndoPosts(cursor: number): Promise<void> {
  await delay(500);
  assert.deepEqual(await undoPosts(cursor), []);
}

test('a bare u on the day book outside a field undoes nothing', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  const cursor = await page.fetchCursor();
  await page.press('u');
  await assertNoUndoPosts(cursor);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await page.pressUndo();
  await visitBackTo(visit);
});

test('a bare u on the chart outside a field undoes nothing', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  const cursor = await page.fetchCursor();
  await page.press('u');
  await assertNoUndoPosts(cursor);
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('Ctrl-Z inside the quick line is left to the browser and posts no undo', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'm 27');
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await assertNoUndoPosts(cursor);
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await pressSequence(page, ['Escape', 'Escape', 'Escape']);
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('Ctrl-Z with the patient card open on the day book changes nothing', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await assertNoUndoPosts(cursor);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await page.pressUndo();
  await visitBackTo(visit);
});

test('Ctrl-Z with the patient card open on the chart changes nothing', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await pressSequence(page, ['Escape', 'Escape', 'Control+k', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await assertNoUndoPosts(cursor);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('the undo row in the menu undoes the arrival from the root with the letter u', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-undo')).toContainText('Undo');
  await page.press('u');
  await visitBackTo(visit);
});

test('the undo row stays out of the menu until the day book has an action to undo', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-patient')).toBeVisible();
  await expect(page.getByTestId('menu-row-undo')).toHaveCount(0);
  await page.press('Escape');
});

test('Esc dismisses the day-book toast and the toast stays up until then', async () => {
  await signIn(page);
  await page.timecop.installBrowser();
  const visit = await visitAllowing(page, 'confirm');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'c']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: ${visit.patient_name}`);
  await page.timecop.advanceBrowser(TOAST_EXPIRY_MS);
  await expect(page.getByTestId('appointment-toast')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
});

test('s on a conflict toast selects the visit that holds the chair', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const actor = await visitAllowing(page, 'arrive');
  const holder = book.appointments.find((card) => card.appointment_id !== actor.appointment_id && card.operatory_id !== null);
  assert.ok(holder);
  await page.setFetchRules([
    {
      urlIncludes: '/arrive',
      method: 'POST',
      respond: {
        status: 409,
        body: {
          error: 'slot_conflict',
          message: 'That time is no longer free.',
          conflicts: [
            {
              role: 'operatory',
              appointment_id: holder.appointment_id,
              patient_name: holder.patient_name,
              starts_local: holder.starts_local,
              ends_local: holder.ends_local,
              office_id: book.office_id,
            },
          ],
        },
      },
    },
  ]);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, actor);
  await pressSequence(page, ['Control+Space', 'a', 'r']);
  await expect(page.getByTestId('appointment-toast')).toContainText(holder.patient_name);
  await expect(page.getByTestId('appointment-toast')).toContainText('holds the chair');
  await expect(page.getByTestId('appointment-toast-show')).toContainText('s Show');
  await page.press('s');
  await expect(visitCard(page, holder)).toHaveAttribute('aria-pressed', 'true');
  await expect(visitCard(page, actor)).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('panel-name')).toHaveText(holder.patient_name);
  await page.setFetchRules([]);
});

test('a second Ctrl-Z after the server already undid the arrival shows the server refusal on the toast', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await page.pressUndo();
  await visitBackTo(visit);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  const refused = await refusalAfter(cursor);
  await expect(page.getByTestId('appointment-toast')).toHaveText(refused);
  await visitBackTo(visit);
});

test('Ctrl-Z after a later change the server does not allow shows the server refusal', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  const seated = await pageJson(page, `/api/appointments/${visit.appointment_id}/seat`, { method: 'POST' });
  assert.equal(seated.ok, true, JSON.stringify(seated.body));
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  const refused = await refusalAfter(cursor);
  assert.equal(refused, 'Only the latest event can be undone.');
  await expect(page.getByTestId('appointment-toast')).toHaveText(refused);
});

async function refusalAfter(cursor: number): Promise<string> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const entry = (await page.fetchLog()).slice(cursor).find((item) => item.url.endsWith('/undo') && item.done);
    if (entry) {
      assert.equal(entry.ok, false);
      const body = JSON.parse(entry.responseBody) as { message?: string };
      assert.ok(body.message, `the refusal carries no message: ${entry.responseBody}`);
      return body.message;
    }
    await delay(50);
  }
  throw new Error('the undo was never posted');
}

test('Ctrl-Z undoes a chart entry after the toast has expired and the entry is gone from the chart', async () => {
  await openMarisolAsClinician(page);
  await page.timecop.installBrowser();
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('chart-toast')).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.timecop.advanceBrowser(TOAST_EXPIRY_MS);
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('the undo row in the chart menu undoes the last entry', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.press('Control+k');
  await expect(page.getByTestId('menu-row-undo')).toContainText('Undo');
  await page.press('u');
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('Ctrl-Z of an entry already undone elsewhere shows the server refusal in the command bar', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  const recorded = await page.fetchCursor();
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  const [post] = (await page.fetchLog()).slice(recorded).filter((item) => item.url.endsWith('/commands') && item.method === 'POST' && item.done);
  const undone = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: commandIdsOf(post).map((id) => ({ command: 'undo', undone_command_id: id, reason: 'test cleanup' })),
    },
  });
  assert.equal(undone.ok, true);
  await page.press('Escape');
  await page.press('Escape');
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  const entry = await commandResponseAfter(cursor);
  assert.equal(entry.ok, false);
  const body = JSON.parse(entry.responseBody) as { error: string; message: string };
  assert.equal(body.message, 'That entry has already been marked as entered in error.');
  await expect(page.getByTestId('quick-line-error')).toHaveText(body.message);
});

async function commandResponseAfter(cursor: number) {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const entry = (await page.fetchLog()).slice(cursor).find((item) => item.url.endsWith('/commands') && item.method === 'POST' && item.done);
    if (entry) return entry;
    await delay(50);
  }
  throw new Error('the chart undo was never posted');
}

test('Esc from the quick line dismisses the chart toast and keeps the entry', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.press('Escape');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

test('Esc in the quick line leaves the toast to the chart-focus Esc and then returns focus to the chart', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('ArrowRight');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await page.press('Escape');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
});

it('Esc in the quick line dismisses the primary teeth toast', () => runKeyboardTest(page, 'Esc in the quick line dismisses the primary teeth toast', async () => {
  await openChartAsClinician(page, 'Theo Lindqvist');
  await page.startKeyboardOnly();
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await pressSequence(page, ['Control+k', 'v', 't']);
  await expect(page.getByTestId('primary-teeth-toast')).toBeVisible();
  await expect(page.getByTestId('primary-teeth-undo')).toContainText('Ctrl+Z Undo');
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await page.press('Escape');
  await expect(page.getByTestId('primary-teeth-toast')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('tooth-A')).toHaveCount(1);
  await page.press('Escape');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
}, () => []));

test('Ctrl-Z still posts the earlier undo after a later chart action the server did not offer to undo', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await expect(page.getByTestId('chart-toast')).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('tooth-28')).toContainText('MISS');
  await page.setFetchRules([
    {
      urlIncludes: '/commands',
      method: 'POST',
      skipBodyIncludes: '"undo"',
      respond: { status: 200, body: { command_id: '', command_ids: [], undoable: false, warnings: [], perio_sites: [] } },
    },
  ]);
  await enterLine('m 27', 'Missing #27');
  await expect(page.getByTestId('chart-toast')).toHaveText('Recorded: Missing #27');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  const entry = await commandResponseAfter(cursor);
  assert.equal(entry.ok, true);
  await expect(page.getByTestId('tooth-28')).not.toContainText('MISS');
  await page.setFetchRules([]);
});

test('on the chart Esc dismisses the toast before it clears the tooth selection and the chart stays open', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 28', 'Missing #28');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Space');
  await enterLine('m 27', 'Missing #27');
  await pressSequence(page, ['Control+k', 'Escape', 'ArrowRight']);
  await expect(page.locator('[data-testid^="tooth-"][aria-pressed="true"]')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await expect(page.locator('[data-testid^="tooth-"][aria-pressed="true"]')).toHaveCount(1);
  await page.press('Escape');
  await expect(page.locator('[data-testid^="tooth-"][aria-pressed="true"]')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toBeVisible();
});

async function undoEntriesOnly(cursor: number): Promise<void> {
  const log = (await page.fetchLog()).slice(cursor);
  const entryIds = log
    .filter((entry) => entry.done && entry.ok && entry.method === 'POST' && entry.url.includes('/commands') && !entry.requestBody.includes('primary_teeth'))
    .flatMap(commandIdsOf);
  const chartId = await chartIdOf(page);
  for (const id of entryIds.reverse()) {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [{ command: 'undo', undone_command_id: id, reason: 'test cleanup' }] },
    });
    assert.equal(response.ok, true, `cleanup undo ${id}: ${JSON.stringify(response.body)}`);
  }
}

const primaryToastName = 'the primary teeth toast shown right after an entry toast stays up past the entry toast timer';
it(primaryToastName, () => runKeyboardTest(page, primaryToastName, async () => {
  await openChartAsClinician(page, 'Theo Lindqvist');
  await page.timecop.installBrowser();
  await page.startKeyboardOnly();
  await page.press('Space');
  await enterLine('m 30', 'Missing #30');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #30');
  await expect(page.getByTestId('tooth-30')).toContainText('MISS');
  await pressSequence(page, ['Control+k', 'v', 't']);
  await expect(page.getByTestId('primary-teeth-toast')).toBeVisible();
  await page.timecop.advanceBrowser(TOAST_EXPIRY_MS + 500);
  await expect(page.getByTestId('primary-teeth-toast')).toBeVisible();
  await page.pressUndo();
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
}, (cursor) => [() => undoEntriesOnly(cursor)]));

for (const direction of ['Shift+Tab', 'Tab']) {
  test(`Ctrl-Z with the chart history list open after ${direction} preserves the chart entry`, async () => {
    await openMarisolAsClinician(page);
    await page.getByTestId('quick-line').focus();
    await enterLine('c 28 o caries', 'Caries O #28');
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
    await pressSequence(page, ['Escape', 'Escape']);
    await page.getByTestId('chart-history').click();
    const panel = page.getByTestId('chart-history-menu');
    await expect(panel).toBeFocused();
    await page.startKeyboardOnly();
    await page.press(direction);
    await expect(panel).not.toBeFocused();
    if (direction === 'Shift+Tab') await expect(page.getByTestId('chart-history')).toBeFocused();
    const cursor = await page.fetchCursor();
    await page.pressUndo();
    await assertNoUndoPosts(cursor);
    await expect(panel).toBeVisible();
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
    if (direction === 'Tab') {
      await page.press('Shift+Tab');
      await expect(panel).toBeFocused();
    }
    await page.press('Escape');
    await expect(panel).toHaveCount(0);
    await page.pressUndo();
    await expect(page.getByTestId('surface-28-O')).toHaveCount(0);
    assert.equal((await undoPosts(cursor)).length, 1);
  });
}

test('switching to another patient chart closes the chart history list', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('chart-history').click();
  await expect(page.getByTestId('chart-history-menu')).toBeVisible();
  await page.startKeyboardOnly();
  await page.press('Shift+Tab');
  await expect(page.getByTestId('chart-history')).toBeFocused();
  await page.press('/');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Marchetti');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: /Marchetti/ })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText('Tobias Marchetti');
  await expect(page.getByTestId('chart-history-menu')).toHaveCount(0);
});

for (const popover of ['tooth history', 'entry context menu']) {
  test(`Ctrl-Z with ${popover} open preserves the chart entry`, async () => {
    await openMarisolAsClinician(page);
    await page.getByTestId('quick-line').focus();
    await enterLine('c 28 o caries', 'Caries O #28');
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
    await enterLine('e 28 mo amalgam', 'Existing amalgam restoration MO #28');
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
    await pressSequence(page, ['Escape', 'Escape']);
    if (popover === 'tooth history') {
      await page.getByTestId('tooth-number-28').click();
    } else {
      await page.getByTestId('surface-28-M').click({ button: 'right' });
    }
    const panel = page.getByTestId(popover === 'tooth history' ? 'tooth-card' : 'chart-context-menu');
    await expect(panel).toBeFocused();
    await page.startKeyboardOnly();
    const cursor = await page.fetchCursor();
    await page.pressUndo();
    await assertNoUndoPosts(cursor);
    await expect(panel).toBeVisible();
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
    await page.press('Escape');
    await expect(panel).toHaveCount(0);
    await page.pressUndo();
    await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
  });
}

test('Ctrl-Z with the day book menu open preserves the arrival', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await arrive(visit);
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('Tab');
  await expect(page.getByTestId('menu-row-find')).toBeFocused();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await assertNoUndoPosts(cursor);
  await expect(page.getByTestId('command-menu')).toBeVisible();
  assert.equal((await visitNow(visit)).flow, 'arrived');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.pressUndo();
  await visitBackTo(visit);
});

