import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import { contrastRatio, minimumRatio, type Rgb } from '../src/design-rules.ts';
import type { BookingAppointmentTypePayload } from '../src/lib/api/types.ts';
import { tintFor } from '../src/lib/layout.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { ledgerKit } from './ledger.ts';

const page = new Browser('prakari-pointer-booking-daybook', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('booking', () => {
  function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
    it(name, async () => {
      await guard(page, name, () => run({ page }));
    });
  }

  function menu(page: Browser) {
    return page.getByRole('dialog', { name: 'Command menu' });
  }

  async function typeMenuFilter(page: Browser, text: string) {
    let value = '';
    for (const character of text) {
      await page.run(['press', character]);
      value += character;
      await expect(page.getByTestId('menu-filter')).toHaveValue(value);
    }
  }

  async function choosePatient(page: Browser, name: string) {
    await page.getByTestId('date-label').click();
    await page.run(['press', '/']);
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeMenuFilter(page, name);
    await expect(menu(page).getByRole('button', { name: new RegExp(name) })).toBeVisible();
    await page.run(['press', 'Enter']);
    const book = page.getByTestId('menu-row-patient.book');
    await expect(book).toBeVisible();
    await expect(book).not.toHaveClass(/dimmed/);
    await page.run(['press', 'b']);
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  }

  test('slash, a name, and b books the preferred opening and undo removes it', async ({ page }) => {
    await signIn(page);
    await choosePatient(page, 'Ashdown');
    await page.run(['press', 'r']);
    await expect(page.getByTestId('menu-row-preferred')).toContainText('Hannah Brooks');
    await expect(page.getByTestId('menu-row-first_available')).toBeVisible();
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const slot = page.locator('[data-testid^="menu-row-slot:"]').first();
    await expect(slot).toHaveText(/\d{4}-\d{2}-\d{2} \d{2}:\d{2} · .+ · .+/);
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('panel-name')).toHaveText('Wren Ashdown');
    await expect(page.getByRole('button', { name: /^Wren Ashdown,/ })).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('appointment-toast')).toContainText('Booked Wren Ashdown.');
    await page.getByTestId('appointment-toast-undo').click();
    await expect(page.getByRole('button', { name: /^Wren Ashdown,/ })).toHaveCount(0);
  });

  test('a ten minute hygiene visit says the dentist exam does not fit', async ({ page }) => {
    await signIn(page);
    await choosePatient(page, 'Ashdown');
    await page.run(['press', 'h']);
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.run(['press', 'o']);
    await typeMenuFilter(page, '10');
    await expect(page.getByTestId('menu-filter')).toHaveValue('10');
    await page.run(['press', 'Enter']);
    await expect(page.getByTestId('appointment-toast')).toContainText(
      'The dentist exam does not fit in this visit.',
    );
  });
});

describe('card-flow', () => {
  function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
    it(name, async () => {
      await guard(page, name, () => run({ page }));
    });
  }

  function card(page: Browser, name: RegExp) {
    return page.getByRole('button', { name });
  }

  test('a booking in the freed slot stays beside the hatched no-show, and a checked-out visit shows the check chip', async ({ page }) => {
    await signIn(page);
    await page.transformDayBook((book) => {
      const missed = book.appointments.find((entry) => entry.patient_name === 'Dmitri Kowalczyk');
      book.appointments.push({ ...missed, appointment_id: 'zz-replacement', patient_name: 'Replacement Person', status: 'scheduled' });
      return book;
    });
    await page.open('/');
    const missed = card(page, /^Dmitri Kowalczyk,/);
    const replacement = card(page, /^Replacement Person,/);
    await expect(missed).toBeVisible();
    await expect(replacement).toBeVisible();
    await expect(missed).toHaveClass(/noshow/);
    await expect(missed).toHaveClass(/hatch/);
    await expect(missed.locator('.name')).toHaveCSS('text-decoration-line', 'line-through');
    await expect(missed.locator('.chip')).toContainText('No-show');
    const checkedOut = card(page, /^Priya Nandakumar,/);
    await expect(checkedOut).toHaveClass(/checked-out/);
    await expect(checkedOut.locator('.check')).toBeVisible();
    await expect(checkedOut.locator('.check')).toContainText('Checked out');
    const a = (await missed.boundingBox())!;
    const b = (await replacement.boundingBox())!;
    assert.equal(a.x + a.width <= b.x || b.x + b.width <= a.x, true);
    await replacement.click();
    await expect(replacement).toHaveAttribute('aria-pressed', 'true');
    await missed.click();
    await expect(missed).toHaveAttribute('aria-pressed', 'true');
    await replacement.click();
    await expect(replacement).toHaveAttribute('aria-pressed', 'true');
  });
});

describe('appointment-type-contrast', () => {
  const { sessionFor, asUser } = ledgerKit(page);

  type RenderedColours = { ink: Rgb; fill: Rgb };

  const RENDER_COLOURS = `(tints) => {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    const rgb = (paint) => {
      context.clearRect(0, 0, 1, 1);
      context.fillStyle = '#000000';
      context.fillStyle = paint;
      context.fillRect(0, 0, 1, 1);
      const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
      return { r, g, b };
    };
    return tints.map((tint) => {
      const probe = document.createElement('div');
      probe.style.cssText = 'color:' + tint.ink + ';background-color:' + tint.fill;
      document.body.appendChild(probe);
      const style = getComputedStyle(probe);
      const rendered = { ink: rgb(style.color), fill: rgb(style.backgroundColor) };
      probe.remove();
      return rendered;
    });
  }`;

  it('every_demo_appointment_type_renders_text_with_contrast_on_its_fill', async () => {
    const cookie = await sessionFor(DEMO_USERS.frontDesk);
    const offices = await asUser<Array<{ id: string }>>(cookie, '/api/offices');
    const types = await asUser<BookingAppointmentTypePayload[]>(cookie, `/api/appointment-types?office_id=${offices.body[0].id}`);
    assert.equal(types.status, 200);
    assert.ok(types.body.length > 0);
    await page.signInAs(DEMO_USERS.frontDesk);
    await page.open('/');
    const tints = types.body.map((type) => tintFor(type.color));
    const data = await page.evalScript(`(${RENDER_COLOURS})(${JSON.stringify(tints)})`);
    const rendered = data.result as RenderedColours[];
    assert.equal(rendered.length, types.body.length);
    const failures = types.body.flatMap((type, index) => {
      const ratio = contrastRatio(rendered[index].ink, rendered[index].fill);
      return ratio < minimumRatio('text') ? [`${type.name} (${type.color}) text ${ratio.toFixed(2)}:1 below ${minimumRatio('text')}`] : [];
    });
    assert.equal(minimumRatio('text'), 4.5);
    assert.deepEqual(failures, []);
  });
});

describe('patient-search', () => {
  it('patient search opens without an error and searches from the first character', async () => {
    await guard(page, 'patient search opens without an error', async () => {
      await signIn(page);
      await page.evalScript(`
        globalThis.__peopleQueries = [];
        const original = window.fetch.bind(window);
        window.fetch = (...args) => {
          const url = String(args[0] instanceof Request ? args[0].url : args[0]);
          if (url.includes('/api/people?')) {
            globalThis.__peopleQueries.push(new URL(url, location.origin).searchParams.get('q'));
          }
          return original(...args);
        };
      `);
      await page.getByTestId('date-label').click();
      await page.run(['press', '/']);
      await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
      await page.run(['wait', '400']);
      await expect(page.getByText('The list could not be loaded.', { exact: true })).toHaveCount(0);
      await expect(page.getByText('No matches', { exact: true })).toBeVisible();
      assert.deepEqual((await page.evalScript('globalThis.__peopleQueries')).result, []);
      await page.run(['press', 'A']);
      await expect(page.getByTestId('menu-filter')).toHaveValue('A');
      const match = page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: /Wren Ashdown/ });
      await expect(match).toBeVisible();
      assert.deepEqual((await page.evalScript('globalThis.__peopleQueries')).result, ['A']);
      for (const character of 'shdown') await page.run(['press', character]);
      await expect(page.getByTestId('menu-filter')).toHaveValue('Ashdown');
      await expect(match).toBeVisible();
      await page.run(['press', 'Escape']);
      await expect(page.getByTestId('menu-filter')).toHaveValue('');
      await page.run(['wait', '400']);
      await expect(page.getByText('No matches', { exact: true })).toBeVisible();
      await expect(page.getByText('The list could not be loaded.', { exact: true })).toHaveCount(0);
      assert.equal((await page.evalScript('globalThis.__peopleQueries.includes("")')).result, false);
    });
  });
});
