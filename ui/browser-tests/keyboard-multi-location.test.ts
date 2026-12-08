import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { OfficeBillingConfigPayload, OfficePayload, ReportPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson, signIn } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  typeIntoFocused,
  visitNamed,
} from './keyboard.ts';

const page = new Browser('prakari-keyboard-multi-location', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

type CapturedDownload = {
  filename: string;
  mime: string;
  csv: string;
};

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function installDownloadCapture(): Promise<void> {
  const ok = await read<boolean>(`(() => {
    const blobs = new Map();
    const downloads = [];
    const origCreate = URL.createObjectURL.bind(URL);
    const origRevoke = URL.revokeObjectURL.bind(URL);
    const origClick = HTMLAnchorElement.prototype.click;
    URL.createObjectURL = (blob) => {
      const url = origCreate(blob);
      blobs.set(url, blob);
      return url;
    };
    URL.revokeObjectURL = (url) => {
      origRevoke(url);
    };
    HTMLAnchorElement.prototype.click = function () {
      const blob = blobs.get(this.href);
      if (blob instanceof Blob) {
        const entry = { filename: this.download, mime: blob.type, csv: '' };
        downloads.push(entry);
        blob.text().then((text) => {
          entry.csv = text;
        });
        return;
      }
      origClick.call(this);
    };
    globalThis.__capturedDownloads = downloads;
    return true;
  })()`);
  assert.equal(ok, true);
}

async function waitForDownloads(expectedCount: number): Promise<CapturedDownload[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const items = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
    if (items.length >= expectedCount && items.every((item) => item.csv !== '')) {
      return items;
    }
    await delay(40);
  }
  const actual = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
  throw new Error(`timed out waiting for ${expectedCount} downloads; got ${JSON.stringify(actual)}`);
}

async function groupedBy(letter: string): Promise<void> {
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press(letter);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
}

test('W17-02 and W17-07: owner configures office billing NPI and inter-office travel buffer via Control+Space s m', async () => {
  await openDayBook(page, DEMO_USERS.owner);
  await page.startKeyboardOnly();
  const offices = (await pageJson(page, '/api/offices')).body as OfficePayload[];
  assert.ok(offices.length >= 1);
  const targetOffice = offices[0];
  assert.ok(targetOffice !== undefined);

  await pressSequence(page, ['Control+Space', 's', 'm']);
  if (offices.length > 1) {
    await expect(page.getByTestId('menu-title')).toHaveText('Office to configure');
    await page.press('1');
  }
  await expect(page.getByTestId('menu-title')).toContainText('Billing & travel');
  await page.press('n');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '1234567893');
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText(
    `Saved billing and travel settings for ${targetOffice.name}.`,
  );

  await pressSequence(page, ['Control+Space', 's', 'm']);
  if (offices.length > 1) {
    await expect(page.getByTestId('menu-title')).toHaveText('Office to configure');
    await page.press('1');
  }
  await expect(page.getByTestId('menu-title')).toContainText('Billing & travel');
  await page.press('r');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '30');
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText(
    `Saved billing and travel settings for ${targetOffice.name}.`,
  );

  const saved = (
    await pageJson(page, `/api/offices/${encodeURIComponent(targetOffice.id)}/billing-config`)
  ).body as OfficeBillingConfigPayload;
  assert.equal(saved.billing_npi, '1234567893');
  assert.equal(saved.require_inter_office_travel_minutes, 30);

  await pressSequence(page, ['Control+Space', 's', 'm']);
  if (offices.length > 1) {
    await page.press('1');
  }
  await expect(page.getByTestId('menu-title')).toContainText('Billing & travel');
  await page.press('r');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '0');
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText(
    `Saved billing and travel settings for ${targetOffice.name}.`,
  );
  const cleared = (
    await pageJson(page, `/api/offices/${encodeURIComponent(targetOffice.id)}/billing-config`)
  ).body as OfficeBillingConfigPayload;
  assert.equal(cleared.require_inter_office_travel_minutes, null);
});

test('W17-04: Production report switches between By location, By provider within location, and Consolidated with transfer visibility', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 't', 'p']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Production');

  await groupedBy('o');
  await expect(page.getByTestId('report-subtitle')).toContainText('By location');

  await groupedBy('l');
  await expect(page.getByTestId('report-subtitle')).toContainText('By provider within location');

  await groupedBy('c');
  await expect(page.getByTestId('report-subtitle')).toContainText('Consolidated');
  await expect(page.getByTestId('report-card')).toContainText('Transfer patients');
  await expect(page.getByTestId('report-card')).toContainText('Transfer net');
});

test('W17-06: Provider collections payroll report switches groupings and exports payroll CSV via x', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await installDownloadCapture();

  const live = (await pageJson(page, '/api/reports/provider_collections')).body as ReportPayload;
  assert.equal(live.name, 'provider_collections');

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('4');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Provider collections');

  await groupedBy('p');
  await expect(page.getByTestId('report-subtitle')).toContainText('By provider');

  await groupedBy('o');
  await expect(page.getByTestId('report-subtitle')).toContainText('By location');

  await groupedBy('l');
  await expect(page.getByTestId('report-subtitle')).toContainText('By provider within location');

  await page.press('x');
  const expectedToast = live.rows.length === 1 ? 'Exported 1 row.' : `Exported ${live.rows.length} rows.`;
  await expect(page.getByTestId('registration-toast')).toHaveText(expectedToast);

  const downloads = await waitForDownloads(1);
  assert.equal(downloads.length, 1);
  const file = downloads[0];
  assert.ok(file !== undefined);
  assert.ok(file.filename.startsWith('provider_collections-'));
  const lines = file.csv.split('\r\n').filter((line) => line !== '');
  assert.equal(lines[0], 'Location,Provider,Collections,Adjustments,Refunds,Net collections');
});

test('W17-03: cross-office provider conflict blocks override when travel time is required and offers override when optional', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const targetVisit = await visitNamed(page, 'Amara Castellanos', 'reschedule');
  await expect(page.locator(`[data-appointment-id="${targetVisit.appointment_id}"]`)).toBeVisible();
  await page.startKeyboardOnly();
  await pressSequence(page, ['a', 'm', 'a', 'r', 'a', 'Enter']);
  await expect(page.getByTestId('panel-name')).toHaveText(targetVisit.patient_name);

  const travelRequiredSentence =
    'Dr. Naomi Abernathy is scheduled at Cedar Ridge North (travel time required: 30 min).';
  await page.setFetchRules([
    {
      urlIncludes: `/api/appointments/${targetVisit.appointment_id}/reschedule`,
      method: 'POST',
      respond: {
        status: 409,
        body: {
          error: 'provider_booked_at_other_office',
          message: travelRequiredSentence,
          role: 'dentist',
          override_allowed: false,
          other_office_id: 'office-north',
          other_office_name: 'Cedar Ridge North',
          travel_minutes: 30,
          travel_required: true,
          conflicts: [],
        },
      },
    },
  ]);

  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText(travelRequiredSentence);
  await expect(page.getByTestId('menu-row-pick-another')).toBeVisible();
  await expect(page.getByTestId('menu-row-override')).toHaveCount(0);
  await page.press('Escape');

  const optionalTravelSentence =
    'Dr. Naomi Abernathy is scheduled at Cedar Ridge North.';
  await page.setFetchRules([
    {
      urlIncludes: `/api/appointments/${targetVisit.appointment_id}/reschedule`,
      method: 'POST',
      respond: {
        status: 409,
        body: {
          error: 'provider_booked_at_other_office',
          message: optionalTravelSentence,
          role: 'dentist',
          override_allowed: true,
          other_office_id: 'office-north',
          other_office_name: 'Cedar Ridge North',
          travel_minutes: 0,
          travel_required: false,
          conflicts: [],
        },
      },
    },
  ]);

  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText(optionalTravelSentence);
  await expect(page.getByTestId('menu-row-pick-another')).toBeVisible();
  await expect(page.getByTestId('menu-row-override')).toBeVisible();
  await page.press('Escape');
  assert.ok(book.office_id.length > 0);
});

test('W17-01 and W17-05: office switcher reflects server-filtered offices and non-admin staff do not see office billing setup', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();

  const offices = (await pageJson(page, '/api/offices')).body as OfficePayload[];
  const optionValues = await read<string[]>(
    `Array.from(document.querySelectorAll('#office-select option')).map((o) => o.value)`,
  );
  assert.deepEqual(
    optionValues,
    offices.map((o) => o.id),
  );

  await pressSequence(page, ['Control+Space', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Setup');
  await expect(page.getByTestId('menu-row-setup.office_billing')).toHaveAttribute('aria-disabled', 'true');
  await expect(page.getByTestId('menu-row-setup.office_billing')).toContainText('Needs office setup access');
  await page.press('Escape');
});
