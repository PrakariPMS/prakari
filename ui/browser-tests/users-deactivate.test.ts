import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';

const manager = new Browser('prakari-users-manager', process.env.PRAKARI_DEMO_URL ?? '');
const leaver = new Browser('prakari-users-leaver', process.env.PRAKARI_DEMO_URL ?? '');
const desk = new Browser('prakari-users-desk', process.env.PRAKARI_DEMO_URL ?? '');

const LEAVER_NAME = 'Stock Front Desk';
const DEACTIVATE_CONFIRM = `Deactivate ${LEAVER_NAME}? Their open sessions end now and they cannot sign in.`;
const DEACTIVATED_TOAST = `Deactivated ${LEAVER_NAME}`;
const UNDO_CONFIRM = `Undo the deactivation of ${LEAVER_NAME}?`;
const UNDONE_TOAST = `Deactivation undone for ${LEAVER_NAME}`;
const DEMO_SIGN_IN_REFUSAL = 'Sign-in is unavailable. Is the server running in demo mode?';

beforeEach(async () => {
  await manager.reset();
  await leaver.reset();
  await desk.reset();
});

after(async () => {
  await manager.close();
  await leaver.close();
  await desk.close();
});

async function closeMenu(page: Browser): Promise<void> {
  for (let step = 0; step < 6; step += 1) {
    if ((await page.getByTestId('command-menu').count()) === 0) return;
    await page.press('Escape');
  }
}

async function undoLeaver(): Promise<void> {
  await closeMenu(manager);
  await pressSequence(manager, ['Control+Space', 's', 'u']);
  await expect(manager.getByTestId('menu-title')).toHaveText('Users');
  await manager.pressText('stock');
  await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
  await manager.press('Enter');
  await expect(manager.getByTestId('menu-title')).toHaveText(LEAVER_NAME);
  await manager.press('u');
  await expect(manager.getByTestId('menu-title')).toHaveText(UNDO_CONFIRM);
  await manager.press('Enter');
  await expect(manager.getByTestId('registration-toast')).toHaveText(UNDONE_TOAST);
}

it('the Users row is dimmed for a front desk user and names users.manage', () =>
  runKeyboardTest(desk, 'the Users row is dimmed for a front desk user and names users.manage', async () => {
    await openDayBook(desk, DEMO_USERS.frontDesk);
    await desk.startKeyboardOnly();
    const cursor = await desk.fetchCursor();
    await pressSequence(desk, ['Control+Space', 's']);
    const row = desk.getByTestId('menu-row-setup.users');
    await expect(row).toHaveClass(/dimmed/);
    await expect(row).toContainText('Needs user management access');
    await desk.press('u');
    await expect(desk.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText('Needs user management access');
    await expect(desk.getByTestId('menu-title')).toHaveText('Setup');
    assert.deepEqual(
      (await desk.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/users')),
      [],
    );
  }));

it("a manager deactivates a signed-in user by keys, that user's open session returns to sign in on its next action, and their password is refused", () =>
  runKeyboardTest(
    manager,
    "a manager deactivates a signed-in user by keys, that user's open session returns to sign in on its next action, and their password is refused",
    async () => {
      await openDayBook(leaver, DEMO_USERS.stockFrontDesk);
      await openDayBook(manager, DEMO_USERS.manager);
      await leaver.startKeyboardOnly();
      await manager.startKeyboardOnly();
      const leaverToken = await leaver.sessionCookie();
      const managerToken = await manager.sessionCookie();
      let deactivated = false;
      try {
        await pressSequence(manager, ['Control+Space', 's', 'u']);
        await expect(manager.getByTestId('menu-title')).toHaveText('Users');
        await manager.pressText('stock');
        await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
        const picked = manager.getByTestId(`menu-row-${DEMO_USERS.stockFrontDesk}`);
        await expect(picked.locator('.label')).toHaveText(LEAVER_NAME);
        await expect(picked).not.toContainText('·');
        await manager.press('Enter');
        await expect(manager.getByTestId('menu-title')).toHaveText(LEAVER_NAME);
        await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
        await expect(manager.getByTestId('menu-row-deactivate')).toContainText('Deactivate');
        await manager.press('d');
        await expect(manager.getByTestId('menu-title')).toHaveText(DEACTIVATE_CONFIRM);
        await manager.press('Enter');
        await expect(manager.getByTestId('registration-toast')).toHaveText(DEACTIVATED_TOAST);
        deactivated = true;
        assert.equal(
          (await leaver.request('/api/session', { headers: { cookie: `session=${leaverToken}` } })).status,
          401,
        );
        assert.equal(
          (await manager.request('/api/session', { headers: { cookie: `session=${managerToken}` } })).status,
          200,
        );
        await leaver.press(']');
        await expect(demoRole(leaver, 'Front desk')).toBeVisible();
        await expect(leaver.getByTestId('operatory-header')).toHaveCount(0);
        const signInCursor = await leaver.fetchCursor();
        await leaver.press('1');
        await expect(leaver.getByRole('alert')).toHaveCount(1);
        await expect(leaver.getByRole('alert')).toHaveText(DEMO_SIGN_IN_REFUSAL);
        const signIns = (await leaver.fetchLog())
          .slice(signInCursor)
          .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/session'));
        assert.deepEqual(
          signIns.map((entry) => [entry.done, entry.status]),
          [[true, 401]],
        );
        await expect(leaver.getByTestId('operatory-header')).toHaveCount(0);
        await expect(demoRole(leaver, 'Front desk')).toBeVisible();
      } finally {
        if (deactivated) await undoLeaver();
      }
    },
  ));
