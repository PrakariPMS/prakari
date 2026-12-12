import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { signIn } from './chart.ts';

const page = new Browser('prakari-schedule-date-picker', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
  await page.setViewport(1440, 900);
});
after(async () => {
  await page.close();
});

it('clicking the schedule date opens a date selector supporting keyboard year/date entry, calendar pick, validation, and Escape', async () => {
  await guard(page, 'schedule date selector', async () => {
    await signIn(page);
    const label = page.getByTestId('date-label');
    await expect(label).toBeVisible();
    const initialDate = (await label.attribute('data-date')) ?? '';
    assert.match(initialDate, /^\d{4}-\d{2}-\d{2}$/);

    // 1. Click date-label -> popover opens with input focused containing current YYYY-MM-DD;
    // type a new date and press Enter to navigate.
    await label.click();
    const popover = page.getByTestId('date-picker-popover');
    await expect(popover).toBeVisible();
    const input = page.getByTestId('date-picker-input');
    await expect(input).toBeFocused();
    await expect(input).toHaveValue(initialDate);

    await input.fill('2025-07-15');
    await expect(input).toHaveValue('2025-07-15');
    await page.press('Enter');
    await expect(popover).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2025-07-15');

    // 2. Re-open, set year to 2024 and month to January, then press Enter on the month select.
    await label.click();
    await expect(popover).toBeVisible();
    const yearInput = page.getByTestId('date-picker-year');
    await yearInput.fill('2024');
    await expect(yearInput).toHaveValue('2024');
    await page.evaluate(() => {
      const sel = document.querySelector<HTMLSelectElement>('[data-testid="date-picker-month"]');
      if (!sel) throw new Error('missing month select');
      sel.value = '1';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    });
    const monthSelect = page.getByTestId('date-picker-month');
    await monthSelect.focus();
    await expect(monthSelect).toBeFocused();
    await page.press('Enter');
    await expect(popover).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2024-01-15');

    // 3. Re-open and pick a day directly from the calendar grid.
    await label.click();
    await expect(popover).toBeVisible();
    await page.locator('[data-testid="date-picker-day"][data-date="2024-01-20"]').click();
    await expect(popover).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2024-01-20');

    // 4. Invalid date shows inline error, stays open, and keeps schedule date unchanged.
    await label.click();
    await expect(popover).toBeVisible();
    await input.fill('2026-02-30');
    await page.press('Enter');
    await expect(page.getByTestId('date-picker-error')).toBeVisible();
    await expect(popover).toBeVisible();
    await expect(label).toHaveAttribute('data-date', '2024-01-20');

    // 5. While open, / and j do not summon command menu or jump behind popover; Escape closes cleanly.
    await input.focus();
    await page.press('/');
    await page.press('j');
    await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
    await page.press('Escape');
    await expect(popover).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2024-01-20');
  });
});

it('g d in the command menu accepts compact typed dates such as 12 13 25 and jumps the schedule', async () => {
  await guard(page, 'quickline g d goto date', async () => {
    await signIn(page);
    const label = page.getByTestId('date-label');
    await expect(label).toBeVisible();
    const initialDate = (await label.attribute('data-date')) ?? '';
    assert.match(initialDate, /^\d{4}-\d{2}-\d{2}$/);
    await page.startKeyboardOnly();

    // 1. Open quickline menu: Ctrl+Space -> g -> d, type "12 13 25", verify live echo, press Enter.
    await page.press('Control+Space');
    await page.press('g');
    await expect(page.getByTestId('menu-row-goto.date')).toBeVisible();
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('12 13 25');
    await expect(page.getByTestId('menu-step-echo')).toHaveText('Saturday, December 13, 2025');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2025-12-13');

    // 2. Invalid date stays in prompt with refusal echo and does not close on Enter.
    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('02 30 26');
    await expect(page.getByTestId('menu-step-echo')).toContainText('Not a real date.');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await expect(label).toHaveAttribute('data-date', '2025-12-13');

    // Escape twice clears filter and backs out cleanly.
    await page.press('Escape');
    await page.press('Escape');
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);

    // 3. Also works when viewing the week view (with leading/extra spaces).
    await page.press('Control+Space');
    await page.press('v');
    await page.press('w');
    await expect(page.getByTestId('week-view')).toBeVisible();
    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText(' 1 15 26');
    await expect(page.getByTestId('menu-step-echo')).toHaveText('Thursday, January 15, 2026');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2026-01-15');

    // 4. Relative offsets (-6m, +4w) step from the currently shown schedule date; today stays real today.
    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('-6m');
    await expect(page.getByTestId('menu-step-echo')).toHaveText('Tuesday, July 15, 2025');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2025-07-15');

    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('-6m');
    await expect(page.getByTestId('menu-step-echo')).toHaveText('Wednesday, January 15, 2025');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2025-01-15');

    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('+4w');
    await expect(page.getByTestId('menu-step-echo')).toHaveText('Wednesday, February 12, 2025');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', '2025-02-12');

    await page.press('Control+Space');
    await page.press('g');
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText('Go to date');
    await page.pressText('today');
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(label).toHaveAttribute('data-date', initialDate);
  });
});
