import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';

const manager = new Browser('prakari-sessions-manager', process.env.PRAKARI_DEMO_URL ?? '');
const dentist = new Browser('prakari-sessions-dentist', process.env.PRAKARI_DEMO_URL ?? '');
const owner = new Browser('prakari-sessions-owner', process.env.PRAKARI_DEMO_URL ?? '');
const desk = new Browser('prakari-sessions-desk', process.env.PRAKARI_DEMO_URL ?? '');

const DENTIST_NAME = 'Dr. Naomi Abernathy';
const MANAGER_NAME = 'Office Manager';
const OWNER_NAME = 'Owner';
const END_CONFIRM = `End ${DENTIST_NAME}'s session?`;
const ENDED_TOAST = `Ended ${DENTIST_NAME}'s session`;
const OWN_SESSION_TOAST = 'This is your current session. Sign out to end it.';
const OWNER_SESSION_TOAST = `You cannot end ${OWNER_NAME}'s session.`;

beforeEach(async () => {
  await manager.reset();
  await dentist.reset();
  await owner.reset();
  await desk.reset();
});

after(async () => {
  await manager.close();
  await dentist.close();
  await owner.close();
  await desk.close();
});

it('the Sessions row is dimmed for a front desk user and names users.manage', () =>
  runKeyboardTest(desk, 'the Sessions row is dimmed for a front desk user and names users.manage', async () => {
    await openDayBook(desk, DEMO_USERS.stockFrontDesk);
    await desk.startKeyboardOnly();
    const cursor = await desk.fetchCursor();
    await pressSequence(desk, ['Control+Space', 's']);
    const row = desk.getByTestId('menu-row-setup.sessions');
    await expect(row).toHaveClass(/dimmed/);
    await expect(row).toContainText('Needs user management access');
    await desk.press('e');
    await expect(desk.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText('Needs user management access');
    await expect(desk.getByTestId('menu-title')).toHaveText('Setup');
    assert.deepEqual(
      (await desk.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/sessions')),
      [],
    );
  }));

it("a manager reviews active sessions via Control+Space s e, ends the dentist's session, and the dentist's next action returns to sign in", () =>
  runKeyboardTest(
    manager,
    "a manager reviews active sessions via Control+Space s e, ends the dentist's session, and the dentist's next action returns to sign in",
    async () => {
      await owner.open('/');
      await demoRole(owner, 'Owner').click();
      await expect(owner.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
      await dentist.open('/');
      await demoRole(dentist, 'Dentist').click();
      await expect(dentist.getByTestId('operatory-header')).toHaveCount(4);
      await expect(dentist.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
      await manager.open('/');
      await demoRole(manager, 'Office manager').click();
      await expect(manager.getByTestId('operatory-header')).toHaveCount(4);
      await expect(manager.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
      await dentist.startKeyboardOnly();
      await manager.startKeyboardOnly();

      const dentistToken = await dentist.sessionCookie();
      const managerToken = await manager.sessionCookie();
      const ownerToken = await owner.sessionCookie();

      await pressSequence(manager, ['Control+Space', 's', 'e']);
      await expect(manager.getByTestId('menu-title')).toHaveText('Sessions');
      const labels = await manager.evaluate(() =>
        Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid^="menu-row-"] .label')).map(
          (node) => (node.textContent ?? '').trim(),
        ),
      );
      assert.ok(
        labels.some((label) =>
          new RegExp(`^${DENTIST_NAME.replace('.', '\\.')} · Chrome · 127\\.0\\.0\\.1 office · since \\d{2}:\\d{2}$`).test(
            label,
          ),
        ),
        `dentist row missing in ${JSON.stringify(labels)}`,
      );
      assert.ok(
        labels.some((label) =>
          new RegExp(`^${MANAGER_NAME} · Chrome · 127\\.0\\.0\\.1 office · since \\d{2}:\\d{2} · Current session$`).test(
            label,
          ),
        ),
        `manager current row missing in ${JSON.stringify(labels)}`,
      );
      assert.ok(
        labels.some((label) =>
          new RegExp(`^${OWNER_NAME} · Chrome · 127\\.0\\.0\\.1 office · since \\d{2}:\\d{2}$`).test(label),
        ),
        `owner row missing in ${JSON.stringify(labels)}`,
      );

      const postCursor = await manager.fetchCursor();
      await manager.pressText('current session');
      await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
      await manager.press('Enter');
      await expect(manager.getByTestId('registration-toast')).toHaveText(OWN_SESSION_TOAST);

      await pressSequence(manager, ['Control+Space', 's', 'e']);
      await expect(manager.getByTestId('menu-title')).toHaveText('Sessions');
      await manager.pressText('owner');
      await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
      await manager.press('Enter');
      await expect(manager.getByTestId('registration-toast')).toHaveText(OWNER_SESSION_TOAST);

      assert.deepEqual(
        (await manager.fetchLog())
          .slice(postCursor)
          .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/sessions')),
        [],
      );

      await pressSequence(manager, ['Control+Space', 's', 'e']);
      await expect(manager.getByTestId('menu-title')).toHaveText('Sessions');
      await manager.pressText('abernathy');
      await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
      await manager.press('Enter');
      await expect(manager.getByTestId('menu-title')).toHaveText(DENTIST_NAME);
      await expect(manager.getByTestId('menu-row-end')).toContainText('End session');
      await manager.press('e');
      await expect(manager.getByTestId('menu-title')).toHaveText(END_CONFIRM);
      await manager.press('Enter');
      await expect(manager.getByTestId('registration-toast')).toHaveText(ENDED_TOAST);

      assert.equal(
        (await dentist.request('/api/session', { headers: { cookie: `session=${dentistToken}` } })).status,
        401,
      );
      assert.equal(
        (await manager.request('/api/session', { headers: { cookie: `session=${managerToken}` } })).status,
        200,
      );
      assert.equal(
        (await owner.request('/api/session', { headers: { cookie: `session=${ownerToken}` } })).status,
        200,
      );

      await dentist.press(']');
      await expect(demoRole(dentist, 'Dentist')).toBeVisible();
      await expect(dentist.getByTestId('operatory-header')).toHaveCount(0);
    },
  ));
