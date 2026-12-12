import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { DEMO_USERS } from './demo-users.ts';
import { dayBookOf, findPatientByKeys, openAt } from './emergency.ts';
import { bindKeyboardTests, settledPostsTo } from './keyboard.ts';

const page = new Browser('prakari-keyboard-emergency-closed', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const OWNER = '01JD0000000000000000000013';
const EARLY = '06:32';
const EARLY_START = '06:30';

async function closeTheOfficeFromToday(): Promise<void> {
  const signedIn = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: OWNER }),
  });
  assert.equal(signedIn.status, 200);
  const cookie = (signedIn.headers.getSetCookie()[0] ?? '').split(';')[0] ?? '';
  const headers = { cookie, 'content-type': 'application/json' };
  const offices = (await (await page.request('/api/offices', { headers })).json()) as Array<{ id: string; timezone: string }>;
  const session = (await (await page.request('/api/session', { headers })).json()) as { server_now: string };
  const [office] = offices;
  assert.ok(office);
  const today = new Date(session.server_now).toLocaleString('sv-SE', { timeZone: office.timezone }).slice(0, 10);
  const closed = await page.request('/api/hours', {
    method: 'POST',
    headers,
    body: JSON.stringify({
      idempotency_key: crypto.randomUUID(),
      office_id: office.id,
      subject: { kind: 'office' },
      starts_on: today,
      weeks: [],
    }),
  });
  assert.equal(closed.status, 200, await closed.text());
}

async function readClosedSignGeometry(): Promise<{
  transform: string;
  dx: number;
  dy: number;
  headTop: number;
  scrollerTop: number;
}> {
  const { result } = await page.evalScript(`(() => {
    const scroller = document.querySelector('[data-testid="grid-scroller"]');
    const head = scroller?.querySelector('.head');
    const ruler = scroller?.querySelector('.ruler');
    const sign = document.querySelector('[data-testid="closed-day"]');
    if (!scroller || !head || !ruler || !sign) return null;
    const scrollerBox = scroller.getBoundingClientRect();
    const headBox = head.getBoundingClientRect();
    const rulerBox = ruler.getBoundingClientRect();
    const signBox = sign.getBoundingClientRect();
    const areaLeft = rulerBox.right;
    const areaTop = headBox.bottom;
    const areaCenterX = areaLeft + (scrollerBox.right - areaLeft) / 2;
    const areaCenterY = areaTop + (scrollerBox.bottom - areaTop) / 2;
    const signCenterX = signBox.left + signBox.width / 2;
    const signCenterY = signBox.top + signBox.height / 2;
    return {
      transform: getComputedStyle(sign).transform,
      dx: Math.abs(signCenterX - areaCenterX),
      dy: Math.abs(signCenterY - areaCenterY),
      headTop: Math.round(headBox.top),
      scrollerTop: Math.round(scrollerBox.top),
    };
  })()`);
  assert.ok(result && typeof result === 'object', 'expected closed sign geometry');
  return result as { transform: string; dx: number; dy: number; headTop: number; scrollerTop: number };
}

function assertTiltedAndCentered(geometry: { transform: string; dx: number; dy: number; headTop: number; scrollerTop: number }): void {
  const match = geometry.transform.match(/^matrix\(([^)]+)\)$/);
  assert.ok(match, `expected rotated matrix transform, got ${geometry.transform}`);
  const parts = match[1].split(',').map((value) => Number(value.trim()));
  assert.ok(Math.abs(parts[1] ?? 0) > 0.05, `expected tilted sign, got ${geometry.transform}`);
  assert.ok(geometry.dx <= 40, `expected horizontal centering within 40px, got dx=${geometry.dx}`);
  assert.ok(geometry.dy <= 40, `expected vertical centering within 40px, got dy=${geometry.dy}`);
  assert.ok(Math.abs(geometry.headTop - geometry.scrollerTop) <= 2, `expected sticky header at top, got headTop=${geometry.headTop} scrollerTop=${geometry.scrollerTop}`);
}

test('an emergency books on a day the office is closed and the day still reads closed', async () => {
  await closeTheOfficeFromToday();
  const opened = await openAt(page, DEMO_USERS.clinician, EARLY);
  const book = await dayBookOf(page, opened.officeId, opened.day);
  assert.equal(book.open_hours, null);
  await expect(page.getByTestId('closed-day')).toBeVisible();
  await expect(page.getByTestId('closed-day')).toHaveText('Closed');
  assertTiltedAndCentered(await readClosedSignGeometry());
  await page.evalScript(`(() => {
    const scroller = document.querySelector('[data-testid="grid-scroller"]');
    if (scroller) scroller.scrollTop = 200;
  })()`);
  await expect(page.getByTestId('closed-day')).toBeVisible();
  assertTiltedAndCentered(await readClosedSignGeometry());
  await page.evalScript(`(() => {
    const scroller = document.querySelector('[data-testid="grid-scroller"]');
    if (scroller) scroller.scrollTop = 0;
  })()`);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Wren Ashdown');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Chair');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const [posted] = await settledPostsTo(page, cursor, /\/api\/appointments$/, 1);
  assert.equal(posted?.status, 200, posted?.responseBody);
  assert.equal((JSON.parse(posted.requestBody) as { starts_local: string }).starts_local, `${opened.day}T${EARLY_START}:00`);
  const booked = JSON.parse(posted.responseBody) as { appointment_id: string };
  await expect(page.locator(`[data-appointment-id="${booked.appointment_id}"]`)).toBeVisible();
  await expect(page.getByTestId('closed-day')).toHaveCount(1);
  await expect(page.getByTestId('closed-day')).toHaveText('Closed');
  const after = await dayBookOf(page, opened.officeId, opened.day);
  assert.equal(after.open_hours, null);
  assert.ok(after.appointments.some((visit) => visit.appointment_id === booked.appointment_id));
});
