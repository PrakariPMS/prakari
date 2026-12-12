import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openMarisolAsClinician, openMarisolChart, signIn } from './chart.ts';
import { demoRole } from './demo-users.ts';

const page = new Browser('prakari-command-bar', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
  await page.setViewport(1440, 900);
});
after(async () => { await page.close(); });

it('a chart state load failure removes the stale quick line', async () => {
  await guard(page, 'chart load failure hides quick line', async () => {
    await openMarisolChart(page);
    await expect(page.getByTestId('quick-line')).toBeVisible();
    await page.routeNetwork('**/api/charts/*/state?**', { abort: true });
    try {
      await page.getByTestId('chart').focus();
      await page.press('[');
      await expect(page.getByRole('alert')).toHaveText('The chart could not be loaded.');
      await expect(page.getByTestId('quick-line')).toHaveCount(0);
    } finally {
      await page.unrouteNetwork();
    }
  });
});

it('a confirmed visit toast sits above the command bar', async () => {
  await guard(page, 'day book toast clears command bar', async () => {
    await signIn(page);
    const visit = page.getByRole('button', { name: /^Amara Castellanos,/ });
    const originalLabel = await visit.attribute('aria-label') ?? '';
    assert.match(originalLabel, /Unconfirmed/);
    await visit.click();
    await page.getByTestId('daybook-bar').locator('.brand').click();
    await page.press('Control+Space');
    await page.press('a');
    await expect(page.getByTestId('menu-row-appointment.confirm')).toBeVisible();
    await page.press('c');
    await expect(page.getByTestId('appointment-toast')).toContainText('Confirmed: Amara Castellanos');
    try {
      await expect(visit).toHaveAttribute('aria-label', `${originalLabel.replace('Unconfirmed', 'Confirmed')}, selected`);
      const toast = await page.getByTestId('appointment-toast').boundingBox();
      const bar = await page.getByTestId('command-bar').boundingBox();
      assert.equal(toast.y + toast.height <= bar.y + 1, true);
    } finally {
      await page.getByTestId('appointment-toast-undo').click();
      await expect(visit).toHaveAttribute('aria-label', `${originalLabel}, selected`);
    }
  });
});

it('the sign-in screen has no command bar and fits the viewport without command bar padding', async () => {
  await guard(page, 'sign-in fits viewport', async () => {
    await page.open('/');
    await expect(demoRole(page, 'Front desk')).toBeVisible();
    await expect(page.getByTestId('command-bar')).toHaveCount(0);
    const document = await page.evaluate(() => ({
      scrollHeight: window.document.documentElement.scrollHeight,
      clientHeight: window.document.documentElement.clientHeight,
    }));
    assert.ok(document.scrollHeight <= document.clientHeight, JSON.stringify(document));
  });
});

it('a single grid scroll reaches the last row above the command bar', async () => {
  await guard(page, 'one grid scroll reaches schedule bottom', async () => {
    await signIn(page);
    assert.equal(await page.evaluate(() => window.scrollY), 0);
    const scroll = await page.getByTestId('grid-scroller').evaluate((element) => {
      const scroller = element as HTMLElement;
      scroller.scrollTop = scroller.scrollHeight;
      return {
        scrollTop: scroller.scrollTop,
        scrollHeight: scroller.scrollHeight,
        clientHeight: scroller.clientHeight,
      };
    });
    assert.ok(scroll.scrollTop > 0, JSON.stringify(scroll));
    assert.equal(scroll.scrollTop + scroll.clientHeight, scroll.scrollHeight);
    const columns = page.getByTestId('operatory-column');
    await expect(columns).toHaveCount(4);
    const lastColumn = await columns.nth(3).boundingBox();
    const bar = await page.getByTestId('command-bar').boundingBox();
    assert.ok(lastColumn.y + lastColumn.height <= bar.y, JSON.stringify({ lastColumn, bar }));
    assert.equal(await page.evaluate(() => window.scrollY), 0);
  });
});

it('Ctrl+K inside the quick line opens the chart menu at the root', async () => {
  await guard(page, 'quick line Ctrl+K opens the root menu', async () => {
    await openMarisolAsClinician(page);
    await page.getByTestId('chart-menu').click();
    await expect(page.getByTestId('command-menu')).toBeVisible();
    await expect(page.getByTestId('menu-row-record.plan')).toBeVisible();
    await page.getByTestId('quick-line').focus();
    await expect(page.getByTestId('quick-line')).toBeFocused();
    await page.press('Control+k');
    await expect(page.getByTestId('menu-row-record.plan')).toHaveCount(0);
    await expect(page.getByTestId('menu-row-goto')).toBeVisible();
    await expect(page.getByTestId('menu-row-record')).toBeVisible();
  });
});

it('the day book echoes Appointment and clears the path on Escape, then echoes the slash and current filter', async () => {
  await guard(page, 'day book command echo', async () => {
    await signIn(page);
    await page.getByRole('button', { name: /^Marisol Vega,/ }).click();
    await page.getByTestId('daybook-bar').locator('.brand').click();
    await page.press('Control+Space');
    await page.press('a');
    await expect(page.getByTestId('command-bar')).toContainText('Appointment');
    await page.press('Escape');
    await expect(page.getByTestId('command-bar')).not.toContainText('Appointment');
    await page.press('Escape');
    await expect(page.getByTestId('menu-echo')).toHaveText('');
    await page.getByTestId('daybook-bar').locator('.brand').click();
    await page.press('/');
    for (const key of 'Ashdown') await page.press(key);
    await expect(page.getByTestId('command-bar')).toContainText('/ Ashdown');
  });
});

it('the chart and day book share the bottom command bar bounds', async () => {
  await guard(page, 'shared command bar bounds', async () => {
    await openMarisolChart(page);
    await expect(page.getByTestId('quick-line')).toBeVisible();
    await expect(page.getByTestId('command-bar')).toHaveCount(1);
    const chart = await page.getByTestId('command-bar').boundingBox();
    await page.getByTestId('chart-back').click();
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await expect(page.getByTestId('menu-echo')).toBeVisible();
    await expect(page.getByTestId('command-bar')).toHaveCount(1);
    const dayBook = await page.getByTestId('command-bar').boundingBox();
    assert.deepEqual(dayBook, chart);
  });
});

it('the command bar pins edge to edge along the bottom at 45px on the chart and day book at 1280x720 and 1920x1080', async () => {
  await guard(page, 'command bar edge to edge box', async () => {
    const measureBar = async () =>
      page.evaluate(() => {
        const bar = document.querySelector('[data-testid="command-bar"]');
        if (!(bar instanceof HTMLElement) || bar.parentElement === null) return null;
        const box = bar.getBoundingClientRect();
        return {
          x: box.x,
          width: box.width,
          bottom: box.bottom,
          height: box.height,
          clientWidth: document.documentElement.clientWidth,
          innerHeight: window.innerHeight,
          offset: bar.parentElement.style.getPropertyValue('--command-bar-offset'),
        };
      });
    const assertPinned = (
      screen: string,
      width: number,
      height: number,
      measured: Awaited<ReturnType<typeof measureBar>>,
    ) => {
      assert.ok(measured);
      const detail = JSON.stringify({ screen, width, height, measured });
      assert.equal(measured.x, 0, detail);
      assert.equal(measured.width, measured.clientWidth, detail);
      assert.equal(measured.bottom, measured.innerHeight, detail);
      assert.equal(measured.height, 45, detail);
      assert.equal(measured.offset, '45px', detail);
    };
    await openMarisolChart(page);
    await expect(page.getByTestId('quick-line')).toBeVisible();
    for (const [width, height] of [
      [1280, 720],
      [1920, 1080],
    ] as const) {
      await page.setViewport(width, height);
      assertPinned('chart', width, height, await measureBar());
    }
    await page.getByTestId('chart-back').click();
    await expect(page.getByTestId('operatory-header')).toHaveCount(4);
    await expect(page.getByTestId('menu-echo')).toBeVisible();
    for (const [width, height] of [
      [1280, 720],
      [1920, 1080],
    ] as const) {
      await page.setViewport(width, height);
      assertPinned('day-book', width, height, await measureBar());
    }
  });
});
