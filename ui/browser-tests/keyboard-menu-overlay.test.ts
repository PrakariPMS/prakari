import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-menu-overlay', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

async function saveOverlayAsOwner(overlay: Record<string, unknown> | null): Promise<void> {
  const token = await page.signInAs(DEMO_USERS.owner);
  const response = await page.request('/api/practice/menu-overlay', {
    method: 'POST',
    headers: {
      cookie: `session=${token}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify({ overlay }),
  });
  assert.equal(response.ok, true, `POST /api/practice/menu-overlay failed: ${response.status}`);
}

async function visibleMenuRows(): Promise<Array<{ id: string; key: string; label: string }>> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid^="menu-row-"]')).map((node) => ({
      id: (node.getAttribute('data-testid') ?? '').replace('menu-row-', ''),
      key: (node.querySelector('kbd.key')?.textContent ?? '').trim(),
      label: (node.querySelector('.label')?.textContent ?? '').trim(),
    })),
  );
}

test('valid practice overlay relabels in position, hides a row, marks favorites and triggers a new link by keyboard', async () => {
  await saveOverlayAsOwner({
    'goto.today': { label: 'Jump to Today' },
    'goto.office': { hidden: true },
    'goto.recall': { favorite: true },
    'goto.quick_recall': {
      key: 'o',
      label: 'Quick Recall',
      target: 'goto.recall',
      aliases: ['hygiene queue'],
      favorite: true,
    },
  });
  try {
    await page.signInAs(DEMO_USERS.stockFrontDesk);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-overlay-error')).toHaveCount(0);

    page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'g']);
    await expect(page.getByTestId('menu-title')).toHaveText('Go to');

    const rows = await visibleMenuRows();
    const ids = rows.map((row) => row.id);
    const scheduleIndex = ids.indexOf('goto.schedule');
    const todayIndex = ids.indexOf('goto.today');
    const nextIndex = ids.indexOf('goto.next');
    assert.ok(scheduleIndex >= 0, `expected goto.schedule in ${JSON.stringify(ids)}`);
    assert.equal(todayIndex, scheduleIndex + 1, `expected goto.today right after goto.schedule in ${JSON.stringify(ids)}`);
    assert.equal(nextIndex, todayIndex + 1, `expected goto.next right after goto.today in ${JSON.stringify(ids)}`);
    assert.equal(rows[todayIndex]?.label, 'Jump to Today');
    assert.equal(ids.includes('goto.office'), false, 'hidden row goto.office should not be shown');
    assert.equal(ids[ids.length - 1], 'goto.quick_recall', `new link should append at end: ${JSON.stringify(ids)}`);
    assert.equal(rows[rows.length - 1]?.key, 'o');
    assert.equal(rows[rows.length - 1]?.label, 'Quick Recall');

    await expect(page.getByTestId('menu-favorite-goto.recall')).toBeVisible();
    await expect(page.getByTestId('menu-favorite-goto.quick_recall')).toBeVisible();
    await expect(page.getByTestId('menu-favorite-goto.today')).toHaveCount(0);

    await page.press('o');
    await expect(page.getByTestId('recall-list')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('recall-list')).toHaveCount(0);

    await page.press('Control+Space');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'hygiene queue');
    await expect(page.locator('[data-testid^="menu-row-"].hi')).toHaveAttribute('data-testid', 'menu-row-goto.quick_recall');
    await page.press('Enter');
    await expect(page.getByTestId('recall-list')).toBeVisible();
  } finally {
    await saveOverlayAsOwner(null);
  }
});

test('invalid practice overlay is ignored as a whole and reported only to administrators', async () => {
  await saveOverlayAsOwner({
    'goto.today': { label: 'Should Not Apply' },
    'goto.office': { key: 't' },
    help: { permission: 'schedule.view' },
  });
  try {
    await page.signInAs(DEMO_USERS.owner);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-overlay-error')).toBeVisible();
    await expect(page.getByTestId('menu-overlay-error')).toContainText('Practice command-menu overlay ignored');
    await expect(page.getByTestId('menu-overlay-error')).toContainText('permission');

    page.startKeyboardOnly();
    await page.press('Control+Space');
    await expect(page.getByTestId('menu-row-help')).toBeVisible();
    await expect(page.getByTestId('menu-row-help')).not.toHaveClass(/dimmed/);
    await page.press('Escape');

    await page.reset();
    await page.signInAs(DEMO_USERS.stockFrontDesk);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-overlay-error')).toHaveCount(0);

    page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'g']);
    await expect(page.getByTestId('menu-title')).toHaveText('Go to');
    const rows = await visibleMenuRows();
    assert.equal(rows.find((row) => row.id === 'goto.today')?.label, 'Today');
    assert.equal(rows.find((row) => row.id === 'goto.office')?.key, 'o');
    await page.press('Escape');
    await page.press('Escape');

    await saveOverlayAsOwner({
      'goto.today': { label: 'Should Not Apply Either' },
      'goto.office': { key: 't' },
    });
    await page.reset();
    await page.signInAs(DEMO_USERS.owner);
    await page.open('/');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('menu-overlay-error')).toBeVisible();
    await expect(page.getByTestId('menu-overlay-error')).toContainText('key t repeats in goto');
  } finally {
    await saveOverlayAsOwner(null);
  }
});
