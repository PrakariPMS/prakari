import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { DayBookPayload, MonthOpeningsPayload } from '../src/lib/api/types.ts';
import { emptyGapAt, gridRange } from '../src/lib/layout.ts';
import { shiftDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { pageJson, signIn } from './chart.ts';
import { untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-schedule-fill-dots', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

async function currentBook(): Promise<DayBookPayload> {
  const dateLabel = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(dateLabel);
  const offices = await pageJson<{ id: string }[]>(page, '/api/offices');
  assert.equal(offices.ok, true);
  const book = await pageJson<DayBookPayload>(
    page,
    `/api/day-book?office_id=${encodeURIComponent(offices.body[0].id)}&date=${encodeURIComponent(dateLabel)}`,
  );
  assert.equal(book.ok, true);
  return book.body;
}

async function clickColumnAtMinute(
  book: DayBookPayload,
  columnIndex: number,
  minuteOfDay: number,
): Promise<void> {
  const range = gridRange(book);
  const ppm = 2;
  const col = page.getByTestId('operatory-column').nth(columnIndex);
  const box = await col.boundingBox();
  const targetY = box.y + (minuteOfDay - range.from) * ppm;
  const targetX = box.x + box.width / 2;
  await page.evalScript(
    `(() => {
      const scroller = document.querySelector('[data-testid="grid-scroller"]');
      if (!scroller) return;
      const col = document.querySelectorAll('[data-testid="operatory-column"]')[${columnIndex}];
      if (!col) return;
      const desiredOffset = ${(minuteOfDay - range.from) * ppm};
      scroller.scrollTop = Math.max(0, desiredOffset - 120);
    })()`,
  );
  const scrolledBox = await col.boundingBox();
  const clickY = scrolledBox.y + (minuteOfDay - range.from) * ppm;
  const clickX = scrolledBox.x + scrolledBox.width / 2;
  assert.ok(Number.isFinite(targetX) && Number.isFinite(targetY));
  await page.mouseMove(clickX, clickY, 1);
  await page.mouseDown();
  await page.mouseUp();
}

test('mini month renders neutral open-slot dots for open days, none for past days, updates across months, and navigates on click', async () => {
  await signIn(page);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  const today = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const todayMonth = today.slice(0, 7);

  const monthEntry = await waitForFetch(page, 0, '/api/schedule/month-openings', 'GET');
  assert.equal(monthEntry.status, 200);
  const fetched = await pageJson<MonthOpeningsPayload>(page, monthEntry.url);
  assert.equal(fetched.ok, true);
  const payload = fetched.body;
  assert.equal(payload.month, todayMonth);

  const todayButton = page.locator(`[data-testid="mini-month-day"][data-date="${today}"]`);
  await expect(todayButton).toBeVisible();
  const todayInfo = payload.days.find((entry) => entry.date === today);
  assert.ok(todayInfo);
  if (todayInfo.dots > 0) {
    await expect(todayButton.locator('[data-testid="mini-month-dots"]')).toHaveAttribute(
      'data-dots',
      String(todayInfo.dots),
    );
  }

  const pastDay = payload.days.find((entry) => entry.date < today);
  if (pastDay !== undefined) {
    assert.equal(pastDay.dots, 0);
    const pastButton = page.locator(`[data-testid="mini-month-day"][data-date="${pastDay.date}"]`);
    await expect(pastButton.locator('[data-testid="mini-month-dots"]')).toHaveCount(0);
    const pastLabel = (await pastButton.attribute('aria-label')) ?? '';
    assert.match(pastLabel, /no open slots$/);
  }

  const futureOpen = payload.days.find((entry) => entry.date > today && entry.dots > 0);
  if (futureOpen !== undefined) {
    const futureButton = page.locator(`[data-testid="mini-month-day"][data-date="${futureOpen.date}"]`);
    const dotsEl = futureButton.locator('[data-testid="mini-month-dots"]');
    await expect(dotsEl).toHaveAttribute('data-dots', String(futureOpen.dots));
    const label = (await futureButton.attribute('aria-label')) ?? '';
    assert.match(label, /open slot/);
    const dotColors = (await page.evalScript(
      `(() => {
        const btn = document.querySelector('[data-testid="mini-month-day"][data-date="${futureOpen.date}"]');
        const dot = btn?.querySelector('.dot');
        if (!dot) return null;
        const probe = document.createElement('span');
        probe.style.background = 'var(--muted)';
        document.body.appendChild(probe);
        const expected = getComputedStyle(probe).backgroundColor;
        probe.remove();
        const alertProbe = document.createElement('span');
        alertProbe.style.background = 'var(--alert)';
        document.body.appendChild(alertProbe);
        const alertColor = getComputedStyle(alertProbe).backgroundColor;
        alertProbe.remove();
        return { actual: getComputedStyle(dot).backgroundColor, expected, alertColor };
      })()`,
    )).result as { actual: string; expected: string; alertColor: string } | null;
    assert.ok(dotColors);
    assert.equal(dotColors.actual, dotColors.expected);
    assert.notEqual(dotColors.actual, dotColors.alertColor);

    await futureButton.click();
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', futureOpen.date);
  }

  const cursorBeforeNext = await page.fetchCursor();
  await page.getByTestId('mini-month-next').click();
  const nextMonthFetch = await waitForFetch(
    page,
    cursorBeforeNext,
    '/api/schedule/month-openings',
    'GET',
  );
  assert.equal(nextMonthFetch.status, 200);
  const nextFetched = await pageJson<MonthOpeningsPayload>(page, nextMonthFetch.url);
  assert.equal(nextFetched.ok, true);
  const nextMonthPayload = nextFetched.body;
  assert.notEqual(nextMonthPayload.month, todayMonth);
  const openInNextMonth = nextMonthPayload.days.find((entry) => entry.dots > 0);
  assert.ok(openInNextMonth);
  await expect(
    page
      .locator(`[data-testid="mini-month-day"][data-date="${openInNextMonth.date}"]`)
      .locator('[data-testid="mini-month-dots"]'),
  ).toHaveAttribute('data-dots', String(openInNextMonth.dots));
});

test('mini month renders 0, 1, 2, and 3 dots with matching accessible labels from month-openings', async () => {
  await signIn(page);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  const book = await currentBook();
  const month = book.date.slice(0, 7);
  const d1 = `${month}-10`;
  const d2 = `${month}-11`;
  const d3 = `${month}-12`;
  const d4 = `${month}-13`;
  const stubbed: MonthOpeningsPayload = {
    office_id: book.office_id,
    month,
    days: [
      { date: d1, closed: false, open_slots: 0, dots: 0 },
      { date: d2, closed: false, open_slots: 1, dots: 1 },
      { date: d3, closed: false, open_slots: 2, dots: 2 },
      { date: d4, closed: false, open_slots: 6, dots: 3 },
    ],
  };
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: '/api/schedule/month-openings',
      respond: { status: 200, body: stubbed },
    },
  ]);
  await page.reload();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');

  const btn0 = page.locator(`[data-testid="mini-month-day"][data-date="${d1}"]`);
  const btn1 = page.locator(`[data-testid="mini-month-day"][data-date="${d2}"]`);
  const btn2 = page.locator(`[data-testid="mini-month-day"][data-date="${d3}"]`);
  const btn3 = page.locator(`[data-testid="mini-month-day"][data-date="${d4}"]`);

  await expect(btn0.locator('[data-testid="mini-month-dots"]')).toHaveCount(0);
  await expect(btn1.locator('[data-testid="mini-month-dots"]')).toHaveAttribute('data-dots', '1');
  await expect(btn2.locator('[data-testid="mini-month-dots"]')).toHaveAttribute('data-dots', '2');
  await expect(btn3.locator('[data-testid="mini-month-dots"]')).toHaveAttribute('data-dots', '3');

  assert.match((await btn0.attribute('aria-label')) ?? '', /no open slots$/);
  assert.match((await btn1.attribute('aria-label')) ?? '', /1 open slot$/);
  assert.match((await btn2.attribute('aria-label')) ?? '', /2 open slots$/);
  assert.match((await btn3.attribute('aria-label')) ?? '', /3 or more open slots$/);
});

test('clicking an empty operatory gap opens Fill, ignores closed/lunch hours, guards Escape and stale loads, and fills an ASAP visit with Undo', async () => {
  await signIn(page);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  const cursor = await page.fetchCursor();
  try {
    await page.getByTestId('mini-month-next').click();
    await untilRequestsSettle(page);
    const todayInNextMonth = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
    let book = await currentBook();
    for (let step = 0; step < 7 && book.open_hours === null; step += 1) {
      const nextDay = shiftDate(book.date, 1);
      await page.locator(`[data-testid="mini-month-day"][data-date="${nextDay}"]`).click();
      await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', nextDay);
      book = await currentBook();
    }
    assert.ok(todayInNextMonth !== '');
    assert.ok(book.open_hours !== null);

    const chairIndex = 1;
    const chair = book.operatories[chairIndex];
    const gap = emptyGapAt(book, chair.id, 10 * 60);
    assert.ok(gap !== null);

    await clickColumnAtMinute(book, chairIndex, 7 * 60 + 20);
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    await clickColumnAtMinute(book, chairIndex, 12 * 60 + 20);
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    await page.setFetchRules([
      {
        method: 'GET',
        urlIncludes: '/api/schedule/gap-candidates',
        holdFirst: true,
        holdUntilReleased: true,
      },
    ]);
    await clickColumnAtMinute(book, chairIndex, gap.from + 20);
    await expect(page.getByTestId('gap-fill-menu')).toBeVisible();
    await expect(page.getByTestId('gap-fill-loading')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);
    await page.releaseHold();
    await untilRequestsSettle(page);
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    await page.setFetchRules([
      {
        method: 'GET',
        urlIncludes: '/api/schedule/gap-candidates',
        respond: { status: 200, body: [] },
      },
    ]);
    await clickColumnAtMinute(book, chairIndex, gap.from + 20);
    await expect(page.getByTestId('gap-fill-empty')).toHaveText(
      'No matching ASAP or unscheduled visits fit this gap.',
    );
    await page.press('j');
    await expect(page.getByTestId('gap-fill-menu')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    await page.setFetchRules([]);
    const fillCursor = await page.fetchCursor();
    await clickColumnAtMinute(book, chairIndex, gap.from + 20);
    const menu = page.getByTestId('gap-fill-menu');
    await expect(menu).toBeVisible();
    await expect(menu).toHaveAttribute('data-operatory-id', chair.id);
    await waitForFetch(page, fillCursor, '/api/schedule/gap-candidates', 'GET');

    const asapCandidate = page
      .locator('[data-testid="gap-fill-candidate"][data-source="asap"]')
      .first();
    await expect(asapCandidate).toBeVisible();
    const chosenId = (await asapCandidate.attribute('data-appointment-id')) ?? '';
    assert.ok(chosenId !== '');

    const postCursor = await page.fetchCursor();
    await asapCandidate.click();
    const rescheduleFetch = await waitForFetch(
      page,
      postCursor,
      `/api/appointments/${chosenId}/reschedule`,
      'POST',
    );
    assert.equal(rescheduleFetch.status, 200);
    const postedBody = JSON.parse(rescheduleFetch.requestBody) as {
      operatory_id: string;
      starts_local: string;
    };
    assert.equal(postedBody.operatory_id, chair.id);
    assert.equal(postedBody.starts_local, `${book.date}T${String(Math.floor(gap.from / 60)).padStart(2, '0')}:${String(gap.from % 60).padStart(2, '0')}:00`);

    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Filled ${chair.name}`);
    await expect(
      page.locator(`[data-testid="appointment-card"][data-appointment-id="${chosenId}"]`),
    ).toBeVisible();
    await waitForFetch(page, postCursor, '/api/schedule/month-openings', 'GET');
  } finally {
    await undoWrites(page, cursor);
  }
});
