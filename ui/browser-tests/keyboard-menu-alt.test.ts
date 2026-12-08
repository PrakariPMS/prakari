import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-menu-alt', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

async function openScheduleAs(user: (typeof DEMO_USERS)[keyof typeof DEMO_USERS]): Promise<void> {
  await page.signInAs(user);
  await page.open('/');
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await untilRequestsSettle(page);
}

test('holding Alt previews goto.today alternate label and badge, resets on release and blur, and executes via Alt+t and Alt+Click', async () => {
  await openScheduleAs(DEMO_USERS.stockFrontDesk);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);

  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Go to');

  const todayRow = page.getByTestId('menu-row-goto.today');
  const officeRow = page.getByTestId('menu-row-goto.office');
  await expect(todayRow).toContainText('Today');
  await expect(page.getByTestId('menu-alt-badge')).toHaveCount(0);

  await page.run(['keydown', 'Alt']);
  try {
    await expect(todayRow).toHaveAttribute('data-alt-active', 'true');
    await expect(todayRow).toContainText('Open a day…');
    await expect(todayRow).toContainText('Pick a day in this week');
    await expect(todayRow.getByTestId('menu-alt-badge')).toHaveText('Alt');
    await expect(officeRow).toContainText('Office');
    const officeAlt = await officeRow.attribute('data-alt-active');
    assert.equal(officeAlt, null);
  } finally {
    await page.run(['keyup', 'Alt']);
  }

  await expect(todayRow).toContainText('Today');
  await expect(page.getByTestId('menu-alt-badge')).toHaveCount(0);

  await page.run(['keydown', 'Alt']);
  try {
    await expect(todayRow).toHaveAttribute('data-alt-active', 'true');
    await page.evaluate(() => {
      window.dispatchEvent(new Event('blur'));
    });
    await expect(page.getByTestId('menu-alt-badge')).toHaveCount(0);
    await expect(todayRow).toContainText('Today');
  } finally {
    await page.run(['keyup', 'Alt']);
  }

  await page.press('Alt+t');
  await expect(page.getByTestId('menu-title')).toHaveText('Day');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Go to');
  await todayRow.click({ modifiers: ['Alt'] });
  await expect(page.getByTestId('menu-title')).toHaveText('Day');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

test('Alt variant on patient.details enforces patient.edit independently from primary patient.view', async () => {
  await openScheduleAs(DEMO_USERS.outsideAccountant);

  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.pressText('Marisol');
  await expect(page.getByRole('button', { name: /Marisol Vega/ })).toBeVisible();
  await page.press('Enter');

  const detailsRow = page.getByTestId('menu-row-patient.details');
  await expect(detailsRow).toBeVisible();
  await expect(detailsRow).toContainText('Details');
  await expect(detailsRow).not.toHaveClass(/dimmed/);

  await page.run(['keydown', 'Alt']);
  try {
    await expect(detailsRow).toHaveAttribute('data-alt-active', 'true');
    await expect(detailsRow).toContainText('Update details');
    await expect(detailsRow.getByTestId('menu-alt-badge')).toHaveText('Alt');
    await expect(detailsRow).toHaveClass(/dimmed/);
    await expect(detailsRow).toContainText('Needs patient editing access');
  } finally {
    await page.run(['keyup', 'Alt']);
  }

  await page.press('Alt+Enter');
  await expect(page.getByRole('status')).toContainText('Needs patient editing access.');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('Escape');

  await page.reset();
  await openScheduleAs(DEMO_USERS.stockFrontDesk);
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);

  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.pressText('Marisol');
  await expect(page.getByRole('button', { name: /Marisol Vega/ })).toBeVisible();
  await page.press('Enter');

  await expect(detailsRow).toBeVisible();
  await page.run(['keydown', 'Alt']);
  try {
    await expect(detailsRow).toHaveAttribute('data-alt-active', 'true');
    await expect(detailsRow).toContainText('Update details');
    await expect(detailsRow).not.toHaveClass(/dimmed/);
  } finally {
    await page.run(['keyup', 'Alt']);
  }

  await page.press('Alt+d');
  await expect(page.getByTestId('menu-title')).toHaveText('Preferred name');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.pressText('mographics');
  await expect(page.getByTestId('menu-filter')).toHaveValue('mographics');
  await expect(detailsRow).toBeVisible();
  await expect(detailsRow).toContainText('Details');

  await page.run(['keydown', 'Alt']);
  try {
    await expect(detailsRow).toHaveAttribute('data-alt-active', 'true');
    await expect(detailsRow).toContainText('Update details');
    await expect(detailsRow.getByTestId('menu-alt-badge')).toHaveText('Alt');
  } finally {
    await page.run(['keyup', 'Alt']);
  }

  await page.press('Alt+Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Preferred name');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});
