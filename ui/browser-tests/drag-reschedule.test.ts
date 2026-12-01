import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { EDGE_BAND_PX } from '../src/lib/drag.ts';
import { Browser, expectLocator as expect, guard, type BrowserElement, type Locator } from './browser.ts';
import { delay, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-drag-reschedule', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, () => run({ page }));
  });
}

function visit(page: Browser) {
  return page.getByRole('button', { name: /^Jasper Quill,/ });
}

function column(page: Browser, index: number) {
  return page.getByTestId('operatory-column').nth(index);
}

async function columnOf(page: Browser, card: Locator): Promise<number> {
  const cardBox = await card.boundingBox();
  for (let index = 0; index < 4; index += 1) {
    const box = await column(page, index).boundingBox();
    if (cardBox.x >= box.x && cardBox.x < box.x + box.width) return index;
  }
  return -1;
}

async function startDragging(page: Browser, card: Locator): Promise<number> {
  const from = await card.center();
  await page.mouseMove(from.x, from.y, 2);
  await page.mouseDown();
  await page.mouseMove(from.x + 12, from.y, 3);
  return from.y;
}

async function dragOverColumn(page: Browser, card: Locator, index: number, below = 0) {
  const y = await startDragging(page, card);
  const box = await column(page, index).boundingBox();
  await page.mouseMove(box.x + box.width / 2, y + below);
}

const PIXELS_PER_MINUTE = 2;
const SECOND_CHAIR = '01JD0000000000000000000042';
const DENTIST = '01JD0000000000000000000030';

async function reschedulePosts(page: Browser) {
  const log = await page.fetchLog();
  return log.filter((entry) => entry.method === 'POST' && entry.url.includes('/reschedule'));
}

test('a drag shows a ghost, and dropping it later in another chair posts that time, the same length, the chair and the provider, with undo', async ({
  page,
}) => {
  await signIn(page);
  await expect(visit(page)).toHaveAttribute('data-movable', 'true');
  await expect(page.getByRole('button', { name: /^Dmitri Kowalczyk,/ })).toHaveAttribute(
    'data-movable',
    'false',
  );
  assert.equal(await columnOf(page, visit(page)), 0);
  await dragOverColumn(page, visit(page), 1, 10 * PIXELS_PER_MINUTE);
  const ghost = page.getByTestId('drag-ghost');
  await expect(ghost).toBeVisible();
  await expect(ghost).toHaveAttribute('data-verdict', 'free');
  await expect(ghost).not.toHaveClass(/conflict/);
  await expect(ghost).toContainText('1:10–2:00');
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toContainText('Rescheduled Jasper Quill.');
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  await expect(visit(page)).toHaveAttribute('aria-pressed', 'true');
  assert.equal(await columnOf(page, visit(page)), 1);
  const posts = await reschedulePosts(page);
  assert.equal(posts.length, 1);
  const body = JSON.parse(posts[0].requestBody);
  assert.match(body.starts_local, /^\d{4}-\d{2}-\d{2}T13:10:00$/);
  assert.equal(body.minutes, 50);
  assert.equal(body.operatory_id, SECOND_CHAIR);
  assert.equal(body.provider_id, DENTIST);
  assert.equal(body.exam_dentist_id, null);
  assert.ok(typeof body.idempotency_key === 'string' && body.idempotency_key !== '');
  await expect(visit(page)).toContainText('1:10–2:00');
  await page.getByTestId('appointment-toast-undo').click();
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  await expect(visit(page)).toContainText('1:00–1:50');
  assert.equal(await columnOf(page, visit(page)), 0);
});

test('a ghost over a booked chair says conflict and the drop surfaces the server refusal', async ({
  page,
}) => {
  await signIn(page);
  await dragOverColumn(page, visit(page), 3);
  const ghost = page.getByTestId('drag-ghost');
  await expect(ghost).toHaveAttribute('data-verdict', 'conflict');
  await expect(ghost).toContainText('Conflict');
  await expect(page.getByTestId('drag-reason')).toContainText('Op 4 is already booked');
  await expect(page.getByTestId('drag-reason')).toBeVisible();
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toContainText(
    'Op 4 is already booked',
  );
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  assert.equal(await columnOf(page, visit(page)), 0);
});

test('a preview answered 200 with a non-JSON body stays silent like a dropped preview', async ({ page }) => {
  await signIn(page);
  try {
    await page.setFetchRules([{ urlIncludes: '/move-check', method: 'GET', failRequest: true }]);
    const droppedCursor = await page.fetchCursor();
    await dragOverColumn(page, visit(page), 1, 10 * PIXELS_PER_MINUTE);
    const ghost = page.getByTestId('drag-ghost');
    await expect(ghost).toBeVisible();
    await expect(ghost).toHaveAttribute('data-verdict', 'free');
    await expect(ghost).not.toHaveClass(/conflict/);
    await expect(page.getByTestId('drag-reason')).toHaveCount(0);
    const droppedChecks = (await page.fetchLog()).slice(droppedCursor).filter((entry) => entry.url.includes('/move-check') && entry.done);
    assert.equal(droppedChecks.length >= 1, true);
    await page.run(['press', 'Escape']);
    await expect(ghost).toHaveCount(0);
    await page.mouseUp();

    await page.setFetchRules([]);
    await page.evalScript(`(() => {
      const inner = window.fetch.bind(window);
      globalThis.__pkRestoreFetch = () => {
        window.fetch = inner;
      };
      window.fetch = async (...args) => {
        const url = typeof args[0] === 'string' ? args[0] : args[0] instanceof Request ? args[0].url : String(args[0]);
        const method = (args[1]?.method ?? (args[0] instanceof Request ? args[0].method : 'GET')).toUpperCase();
        const response = await inner(...args);
        if (method === 'GET' && url.includes('/move-check') && response.ok) {
          return new Response('<html>proxy ok</html>', { status: 200, headers: { 'content-type': 'text/html' } });
        }
        return response;
      };
    })()`);
    const unreadableCursor = await page.fetchCursor();
    await dragOverColumn(page, visit(page), 1, 10 * PIXELS_PER_MINUTE);
    await expect(ghost).toBeVisible();
    await expect(ghost).toHaveAttribute('data-verdict', 'free');
    await expect(ghost).not.toHaveClass(/conflict/);
    await expect(page.getByTestId('drag-reason')).toHaveCount(0);
    const unreadableChecks = (await page.fetchLog())
      .slice(unreadableCursor)
      .filter((entry) => entry.url.includes('/move-check') && entry.done);
    assert.equal(unreadableChecks.length >= 1, true);
    assert.equal(unreadableChecks.every((entry) => entry.status === 200), true);
    await page.run(['press', 'Escape']);
    await expect(ghost).toHaveCount(0);
    await page.mouseUp();
    await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
    assert.equal((await reschedulePosts(page)).length, 0);
  } finally {
    await page.run(['press', 'Escape']);
    await page.setFetchRules([]);
    await page.evalScript('if (typeof globalThis.__pkRestoreFetch === "function") globalThis.__pkRestoreFetch()');
    await page.mouseUp();
  }
});

test('escape during a drag, and dropping back on the origin, cancel it and nothing is posted', async ({ page }) => {
  await signIn(page);
  await dragOverColumn(page, visit(page), 1);
  await expect(page.getByTestId('drag-ghost')).toBeVisible();
  await page.run(['press', 'Escape']);
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  assert.equal(await columnOf(page, visit(page)), 0);
  assert.equal((await reschedulePosts(page)).length, 0);
  const card = visit(page);
  const from = await card.center();
  await page.mouseMove(from.x, from.y, 2);
  await page.mouseDown();
  await page.mouseMove(from.x, from.y + 40, 4);
  await expect(page.getByTestId('drag-ghost')).toBeVisible();
  await page.mouseMove(from.x, from.y, 4);
  await page.mouseUp();
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  assert.equal(await columnOf(page, card), 0);
  assert.equal((await reschedulePosts(page)).length, 0);
});

test('a user without schedule.book cannot drag a visit, and a visit that cannot be rescheduled does not start a drag', async ({ page }) => {
  await page.signInAs(DEMO_USERS.billing);
  await page.open('/');
  await page.waitForPermissions();
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await expect(visit(page)).toHaveAttribute('data-movable', 'false');
  const from = await visit(page).center();
  await page.mouseMove(from.x, from.y, 2);
  await page.mouseDown();
  await page.mouseMove(from.x + 150, from.y + 30, 6);
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  await page.mouseUp();
  const noShow = await page.getByRole('button', { name: /^Dmitri Kowalczyk,/ }).center();
  await page.mouseMove(noShow.x, noShow.y, 2);
  await page.mouseDown();
  await page.mouseMove(noShow.x + 150, noShow.y + 30, 6);
  await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
  await page.mouseUp();
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
  assert.equal((await reschedulePosts(page)).length, 0);
});

const DASH = '\u2013';
const MORNING = `8:00${DASH}9:15`;
const LATER = `4:00${DASH}5:15`;
const LATER_MINUTE = 16 * 60;
const MORNING_MINUTE = 8 * 60;
const CHAIR_ONE = '01JD0000000000000000000041';
const SCROLL_LIMIT_MS = 10_000;

type GridReading = {
  scrollTop: number;
  scrollLeft: number;
  scrollHeight: number;
  clientHeight: number;
  scrollerBottom: number;
  scrollerLeft: number;
  scrollerRight: number;
  headBottom: number;
  colsTop: number;
  hourGap: number;
  targetTop: number;
  viewportHeight: number;
};

function marisol(page: Browser) {
  return page.getByRole('button', { name: /^Marisol Vega,/ });
}

async function readGrid(page: Browser): Promise<GridReading> {
  return page.getByTestId('grid-scroller').evaluate((element: BrowserElement) => {
    const scroller = element.getBoundingClientRect();
    const head = element.querySelector('.head')?.getBoundingClientRect();
    const cols = element.querySelector('.cols')?.getBoundingClientRect();
    const hours = [...element.querySelectorAll('.hour')];
    const topOf = (label: string) => {
      const node = hours.find((entry) => (entry.textContent ?? '').trim() === label);
      return node === undefined ? null : node.getBoundingClientRect().top;
    };
    const eight = topOf('8 AM');
    const nine = topOf('9 AM');
    return {
      scrollTop: element.scrollTop,
      scrollLeft: element.scrollLeft,
      scrollHeight: element.scrollHeight,
      clientHeight: element.clientHeight,
      scrollerBottom: scroller.bottom,
      scrollerLeft: scroller.left,
      scrollerRight: scroller.right,
      headBottom: head?.bottom ?? scroller.top,
      colsTop: cols?.top ?? scroller.top,
      hourGap: eight === null || nine === null ? -1 : nine - eight,
      targetTop: topOf('4 PM') ?? -1,
      viewportHeight: window.innerHeight,
    };
  });
}

type BandDrag = { x: number; grabY: number; colsTop: number; scrollTop: number };

async function holdBottomBand(page: Browser): Promise<BandDrag> {
  await page.setViewport(1280, 720);
  await signIn(page);
  const card = marisol(page);
  await expect(card).toHaveAttribute('data-movable', 'true');
  await expect(card).toContainText(MORNING);
  const before = await readGrid(page);
  assert.equal(before.scrollTop, 0);
  assert.equal(before.scrollLeft, 0);
  assert.equal(before.scrollHeight > before.clientHeight, true, `scrollHeight ${before.scrollHeight} clientHeight ${before.clientHeight}`);
  assert.equal(before.targetTop > before.scrollerBottom, true, `4 PM at ${before.targetTop}, scroller bottom ${before.scrollerBottom}`);
  assert.equal(Math.round(before.hourGap), 60 * PIXELS_PER_MINUTE);
  const center = await card.center();
  const parked = await readGrid(page);
  assert.equal(parked.scrollTop, 0);
  const x = Math.round(center.x);
  const grabY = Math.round(center.y);
  assert.equal(x > parked.scrollerLeft + EDGE_BAND_PX && x < parked.scrollerRight - EDGE_BAND_PX, true);
  await page.mouseMove(x, grabY, 1);
  await page.mouseDown();
  const grabbed = await readGrid(page);
  const y = Math.round(grabbed.scrollerBottom - 1);
  assert.equal(y > 0 && y < grabbed.viewportHeight, true, `band y ${y} viewport ${grabbed.viewportHeight}`);
  await page.mouseMove(x, y, 1);
  await expect(page.getByTestId('drag-ghost')).toBeVisible();
  return { x, grabY, colsTop: grabbed.colsTop, scrollTop: grabbed.scrollTop };
}

function laterClientY(reading: GridReading, drag: BandDrag): number {
  return Math.round(drag.grabY + (reading.colsTop - drag.colsTop) + (LATER_MINUTE - MORNING_MINUTE) * PIXELS_PER_MINUTE);
}

async function moveChecksFor(page: Browser, startsLocal: string): Promise<number> {
  const log = await page.fetchLog();
  return log.filter((entry) => {
    if (!entry.url.includes('/move-check')) return false;
    const query = entry.url.split('?')[1] ?? '';
    return new URLSearchParams(query).get('starts_local') === startsLocal;
  }).length;
}

async function scrollToLater(page: Browser, drag: BandDrag): Promise<void> {
  const deadline = Date.now() + SCROLL_LIMIT_MS;
  let last = await readGrid(page);
  while (Date.now() < deadline) {
    last = await readGrid(page);
    const clientY = laterClientY(last, drag);
    const safeLow = last.headBottom + EDGE_BAND_PX + 1;
    const safeHigh = last.scrollerBottom - EDGE_BAND_PX - 1;
    if (last.scrollTop > drag.scrollTop && clientY >= safeLow && clientY <= safeHigh) {
      await page.mouseMove(drag.x, clientY, 1);
      await delay(80);
      const from = await page.getByTestId('drag-ghost').attribute('data-from');
      const settled = await readGrid(page);
      await delay(120);
      const still = await page.getByTestId('drag-ghost').attribute('data-from');
      const again = await readGrid(page);
      if (from === String(LATER_MINUTE) && still === String(LATER_MINUTE) && again.scrollTop === settled.scrollTop) return;
      continue;
    }
    const bandY = clientY < safeLow ? Math.round(last.headBottom + 1) : Math.round(last.scrollerBottom - 1);
    await page.mouseMove(drag.x, bandY, 1);
    await delay(40);
  }
  assert.fail(`scrollTop stayed ${last.scrollTop} (started ${drag.scrollTop}); 4 PM at ${last.targetTop}, scroller bottom ${last.scrollerBottom}`);
}

async function undoReschedule(page: Browser): Promise<void> {
  await page.mouseUp();
  const undo = page.getByTestId('appointment-toast-undo');
  if ((await undo.count()) === 0) return;
  await undo.click();
  await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
}

test('holding a drag in the bottom edge band scrolls the grid and the drop posts the later time the ghost shows', async ({ page }) => {
  try {
    const drag = await holdBottomBand(page);
    await scrollToLater(page, drag);
    const ghost = page.getByTestId('drag-ghost');
    await expect(ghost).toHaveAttribute('data-from', String(LATER_MINUTE));
    assert.equal(await ghost.locator('.ghosttime').text(), LATER);
    const parked = await readGrid(page);
    assert.equal(parked.scrollTop > drag.scrollTop, true, `scrollTop ${parked.scrollTop} from ${drag.scrollTop}`);
    assert.equal(parked.scrollLeft, 0);
    const date = await page.getByTestId('date-label').attribute('data-date');
    assert.equal(date !== null && /^\d{4}-\d{2}-\d{2}$/.test(date), true);
    const startsLocal = `${date}T16:00:00`;
    const checkDeadline = Date.now() + waitDeadline();
    let checks = 0;
    while (Date.now() < checkDeadline) {
      checks = await moveChecksFor(page, startsLocal);
      if (checks >= 1) break;
      await delay(50);
    }
    assert.equal(checks >= 1, true, `move-check count for ${startsLocal} was ${checks}`);
    await page.mouseUp();
    await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
    const posts = await reschedulePosts(page);
    assert.equal(posts.length, 1);
    const body = JSON.parse(posts[0].requestBody);
    assert.equal(body.starts_local, startsLocal);
    assert.equal(body.minutes, 75);
    assert.equal(body.operatory_id, CHAIR_ONE);
    assert.equal(body.provider_id, DENTIST);
    assert.equal(body.exam_dentist_id, null);
  } finally {
    await undoReschedule(page);
  }
});

function clockFromMinutes(minutes: number): string {
  const hours = String(Math.floor(minutes / 60)).padStart(2, '0');
  const rest = String(minutes % 60).padStart(2, '0');
  return `${hours}:${rest}`;
}

test('a still pointer held in the bottom band scrolls the grid, the ghost follows the scroll, and releasing without moving posts the slot the ghost shows', async ({ page }) => {
  try {
    await holdBottomBand(page);
    const ghost = page.getByTestId('drag-ghost');
    const entry = await ghost.attribute('data-from');
    assert.equal(entry !== null && /^\d+$/.test(entry), true, `entry data-from ${entry}`);
    const entryMinutes = Number(entry);
    const scrollDeadline = Date.now() + SCROLL_LIMIT_MS;
    let grid = await readGrid(page);
    while (Date.now() < scrollDeadline) {
      grid = await readGrid(page);
      if (Math.abs(grid.scrollTop - (grid.scrollHeight - grid.clientHeight)) <= 1) break;
      await delay(40);
    }
    const maximum = grid.scrollHeight - grid.clientHeight;
    assert.equal(
      Math.abs(grid.scrollTop - maximum) <= 1,
      true,
      `scrollTop ${grid.scrollTop} never reached ${maximum}`,
    );
    const slotDeadline = Date.now() + SCROLL_LIMIT_MS;
    let shown = await ghost.attribute('data-from');
    while (Date.now() < slotDeadline) {
      shown = await ghost.attribute('data-from');
      if (shown !== null && Number(shown) > entryMinutes) break;
      await delay(40);
    }
    assert.equal(
      shown !== null && Number(shown) > entryMinutes,
      true,
      `data-from ${shown} did not advance past ${entry}`,
    );
    const date = await page.getByTestId('date-label').attribute('data-date');
    assert.equal(date !== null && /^\d{4}-\d{2}-\d{2}$/.test(date), true);
    const advanced = `${date}T${clockFromMinutes(Number(shown))}:00`;
    const checkDeadline = Date.now() + SCROLL_LIMIT_MS;
    let checks = 0;
    while (Date.now() < checkDeadline) {
      checks = await moveChecksFor(page, advanced);
      if (checks >= 1) break;
      await delay(50);
    }
    assert.equal(checks >= 1, true, `move-check count for ${advanced} was ${checks}`);
    await delay(120);
    const settled = await ghost.attribute('data-from');
    assert.equal(settled, shown, `data-from moved from ${shown} to ${settled} with the pointer still`);
    const postedFrom = await ghost.attribute('data-from');
    assert.equal(postedFrom, shown);
    await page.mouseUp();
    await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
    const posts = await reschedulePosts(page);
    assert.equal(posts.length, 1);
    const body = JSON.parse(posts[0].requestBody);
    assert.equal(body.starts_local, `${date}T${clockFromMinutes(Number(postedFrom))}:00`);
    assert.equal(body.minutes, 75);
    assert.equal(body.operatory_id, CHAIR_ONE);
    assert.equal(body.provider_id, DENTIST);
    assert.equal(body.exam_dentist_id, null);
  } finally {
    await undoReschedule(page);
  }
});

test('escape during an edge-band scroll stops the scroll and posts nothing', async ({ page }) => {
  try {
    const drag = await holdBottomBand(page);
    const deadline = Date.now() + SCROLL_LIMIT_MS;
    let scrolled = await readGrid(page);
    while (Date.now() < deadline && scrolled.scrollTop <= drag.scrollTop) {
      const y = Math.round(scrolled.scrollerBottom - 1);
      await page.mouseMove(drag.x, y, 1);
      await delay(40);
      scrolled = await readGrid(page);
    }
    assert.equal(scrolled.scrollTop > drag.scrollTop, true, `scrollTop ${scrolled.scrollTop} from ${drag.scrollTop}`);
    await page.run(['press', 'Escape']);
    await expect(page.getByTestId('drag-ghost')).toHaveCount(0);
    await expect(page.getByTestId('grid-scroller')).not.toHaveClass(/dragging/);
    const stopped = await readGrid(page);
    await delay(400);
    const later = await readGrid(page);
    assert.equal(later.scrollTop, stopped.scrollTop);
    await page.mouseUp();
    await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
    assert.equal((await reschedulePosts(page)).length, 0);
    await expect(marisol(page)).toContainText(MORNING);
  } finally {
    await page.mouseUp();
  }
});
