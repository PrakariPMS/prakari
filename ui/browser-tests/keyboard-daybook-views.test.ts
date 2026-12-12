import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { AppointmentPayload, ChartSummaryPayload, LabPayload, SummaryPlanItemPayload } from '../src/lib/api/types.ts';
import { itemState } from '../src/lib/chart/planCard.ts';
import { shiftDate } from '../src/lib/time.ts';
import { ageYears, balanceText, identityLine, labText } from '../src/lib/visitDetail.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, type BrowserElement, expectLocator as expect, guard, PERMISSIONS_PROBE } from './browser.ts';
import { chartIdNamed, chartIdOf, delay, pageJson, signIn, signInClinician } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, highlightedOpening, landedVisit, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-daybook-views', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('day-book', () => {
  const browser = page;

  async function signIn(): Promise<void> {
    await browser.open('/');
    await demoRole(browser, 'Front desk').click();
    const headers = browser.getByTestId('operatory-header');
    await headers.waitFor({ count: 4 });
    assert.equal(await headers.count(), 4);
  }

  it('front desk signs in, opens a visit, and privacy view hides the full patient name in the grid, the panel, the chips and the patient search', async () => {
    await guard(
      browser,
      'front desk signs in, opens a visit, and privacy view hides the full patient name in the grid, the panel, the chips and the patient search',
      async () => {
        await signIn();
        await browser.signInAs(DEMO_USERS.frontDesk);
        await browser.open('/');
        await browser.getByTestId('operatory-header').waitFor({ count: 4 });

        assert.ok((await browser.getByTestId('operatory-header').first().text()).includes('Op 1'));
        assert.ok((await browser.getByTestId('appointment-card').count()) > 0);

        const card = browser.getByRole('button', { name: /^Marisol Vega,/ });
        await card.click();

        const panel = browser.getByTestId('side-panel');
        const book = await liveBook(browser);
        const visit = book.appointments.find(
          (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001',
        );
        assert.ok(visit);
        assert.ok(visit.birth_date);
        assert.equal(visit.plan_name, 'PPO');
        assert.notEqual(visit.plan_name, 'Cigna');
        assert.equal(visit.balance_cents, 29500);
        assert.equal(visit.lab?.stage, 'received');
        assert.equal(visit.lab?.overdue, false);
        assert.equal(visit.lab?.due_on, null);
        assert.equal(visit.lab?.is_try_in, false);
        assert.deepEqual(visit.lab?.allowed_actions, []);
        assert.deepEqual(visit.alerts, [
          'Penicillin · Rash',
          'Premed · Amoxicillin 2 g, 1 hour before',
          'Anticoagulant · Warfarin',
          'ASA II',
        ]);
        if (visit.birth_date.slice(5, 10) === book.date.slice(5, 10)) {
          assert.equal(ageYears(visit.birth_date, book.date), 38);
        }
        const line = identityLine(visit, book.date);
        assert.equal(line, `38 y · DOB ${visit.birth_date} · C-1001 · PPO`);
        assert.equal(await panel.getByTestId('panel-name').text(), 'Marisol Vega');
        assert.equal(await panel.getByTestId('panel-chart').text(), 'C-1001');
        assert.equal((await panel.getByTestId('open-chart').text()).replace(/\s+/g, ' ').trim(), 'Chart Enter');
        assert.equal(await panel.getByTestId('open-chart').attribute('aria-keyshortcuts'), 'Enter');
        assert.equal((await panel.getByTestId('panel-identity').text()).trim(), line);
        assert.equal((await panel.getByTestId('panel-balance').text()).trim(), balanceText(29500));
        assert.equal((await panel.getByTestId('panel-balance').text()).trim(), 'Balance $295.00');
        assert.ok(visit.lab);
        assert.equal((await panel.getByTestId('panel-lab').text()).trim(), labText(visit.lab, book.date));
        assert.equal((await panel.getByTestId('panel-lab').text()).trim(), 'Lab received');
        assert.deepEqual(await panel.getByTestId('panel-alert').allTextContents(), visit.alerts);
        assert.equal(await card.attribute('aria-pressed'), 'true');

        await browser.getByRole('button', { name: 'Privacy view' }).click();

        assert.equal(await panel.getByTestId('panel-name').text(), 'M. Vega');
        assert.equal(await browser.getByRole('button', { name: /^M\. Vega,/ }).visible(), true);
        assert.equal(await browser.getByText('Marisol Vega').count(), 0);
        assert.equal(await panel.getByTestId('panel-chart').text(), 'C-1001');
        assert.equal((await panel.getByTestId('panel-identity').text()).trim(), line);
        assert.equal((await panel.getByTestId('panel-balance').text()).trim(), 'Balance $295.00');
        assert.equal((await panel.getByTestId('panel-lab').text()).trim(), 'Lab received');
        assert.deepEqual(await panel.getByTestId('panel-alert').allTextContents(), visit.alerts);

        await expect(browser.getByRole('button', { name: /^M\. Vega,/ })).toContainText(/Waiting · \d+m/);
        await expect(browser.getByRole('button', { name: /^T\. Lindqvist,/ })).toContainText('In chair');
        await expect(browser.getByRole('button', { name: /^P\. Nandakumar,/ }).locator('.check')).toBeVisible();

        await browser.getByTestId('daybook-bar').locator('.brand').click();
        await browser.press('/');
        await browser.pressText('Marisol');
        const menu = browser.getByRole('dialog', { name: 'Command menu' });
        await expect(menu.getByRole('button', { name: /M\. Vega/ })).toContainText('C-1001');
        await expect(menu.getByRole('button', { name: /Marisol/ })).toHaveCount(0);
      },
    );
  });

  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

  function futureDue(bookDate: string): string {
    const ahead = shiftDate(bookDate, 20);
    return ahead.slice(5, 7) === bookDate.slice(5, 7) ? shiftDate(bookDate, 40) : ahead;
  }

  function panelDue(due: string, bookDate: string): string {
    const month = MONTHS[Number(due.slice(5, 7)) - 1];
    const day = String(Number(due.slice(8, 10)));
    return due.slice(0, 4) === bookDate.slice(0, 4) ? `${month} ${day}` : `${month} ${day}, ${due.slice(0, 4)}`;
  }

  async function chartSummary(chartId: string): Promise<ChartSummaryPayload> {
    const response = await pageJson(browser, `/api/charts/${chartId}/summary`);
    assert.equal(response.ok, true);
    return response.body as ChartSummaryPayload;
  }

  async function postCommand(chartId: string, command: Record<string, unknown>): Promise<void> {
    const response = await pageJson(browser, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
  }

  async function planItem(chartId: string, tooth: string): Promise<SummaryPlanItemPayload> {
    const found = (await chartSummary(chartId)).plan?.items.find((item) => item.target === tooth);
    assert.ok(found, `no plan item on ${tooth}`);
    return found;
  }

  async function caseOnTooth(chartId: string, tooth: string) {
    return (await chartSummary(chartId)).lab_cases.find((entry) => entry.items.some((item) => item.item_text.startsWith(`#${tooth} `)));
  }

  async function sendLinkedCase(chartId: string, tooth: string, due: string, appointmentId: string): Promise<void> {
    const item = await planItem(chartId, tooth);
    const labs = await pageJson(browser, '/api/labs');
    assert.equal(labs.ok, true);
    const lab = (labs.body as LabPayload[]).find((entry) => entry.name === 'Dental Arts');
    assert.ok(lab, 'the demo lab is not in the directory');
    const dentist = (await chartSummary(chartId)).identity.provider_of_record;
    assert.ok(dentist, 'the demo patient has no provider of record');
    await postCommand(chartId, {
      command: 'send_lab_case',
      plan_item_ids: [item.plan_item_id],
      lab_id: lab.id,
      provider_id: dentist.id,
      material: 'Zirconia',
      impression_on: '2020-01-01',
      impression_method: 'impression',
      due_on: due,
      appointment_id: appointmentId,
    });
  }

  async function receiveTooth(chartId: string, tooth: string): Promise<void> {
    const found = await caseOnTooth(chartId, tooth);
    if (!found || found.stage === 'received') return;
    await postCommand(chartId, { command: 'receive_lab_case', lab_case_id: found.id });
  }

  async function showBook(): Promise<void> {
    await browser.reload();
    await browser.waitUntilAll(
      [browser.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
      'four operatory headers and loaded permissions',
    );
  }

  function marisolVisit(appointments: AppointmentPayload[], appointmentId: string): AppointmentPayload {
    const visit = appointments.find((entry) => entry.appointment_id === appointmentId);
    assert.ok(visit);
    return visit;
  }

  it('the detail panel of a seat visit shows the lab due date, and a case due today reads not back with its date', async () => {
    await guard(
      browser,
      'the detail panel of a seat visit shows the lab due date, and a case due today reads not back with its date',
      async () => {
        await signInClinician(browser);
        const chartId = await chartIdNamed(browser, 'Marisol Vega');
        const opening = await liveBook(browser);
        const seated = opening.appointments.find(
          (entry) => entry.patient_name === 'Marisol Vega' && entry.chart_number === 'C-1001' && entry.starts_local.startsWith(opening.date),
        );
        assert.ok(seated);
        assert.equal(seated.lab?.stage, 'received');
        assert.equal(seated.lab?.overdue, false);
        assert.equal(seated.lab?.due_on, null);
        const future = futureDue(opening.date);
        assert.notEqual(future, opening.date);
        assert.notEqual(future.slice(5, 7), opening.date.slice(5, 7));
        try {
          await sendLinkedCase(chartId, '21', future, seated.appointment_id);
          await showBook();
          await browser.startKeyboardOnly();
          const sentBook = await liveBook(browser);
          const sent = marisolVisit(sentBook.appointments, seated.appointment_id);
          assert.equal(sentBook.date, opening.date);
          assert.equal(sent.lab?.stage, 'sent');
          assert.equal(sent.lab?.overdue, false);
          assert.equal(sent.lab?.due_on, future);
          await selectVisitWithKeys(browser, sent);
          assert.equal((await browser.getByTestId('panel-lab').text()).trim(), `Lab sent · due ${panelDue(future, sentBook.date)}`);
          await receiveTooth(chartId, '21');
          await sendLinkedCase(chartId, '22', opening.date, seated.appointment_id);
          await showBook();
          await browser.startKeyboardOnly();
          const lateBook = await liveBook(browser);
          const late = marisolVisit(lateBook.appointments, seated.appointment_id);
          assert.equal(late.lab?.stage, 'sent');
          assert.equal(late.lab?.overdue, true);
          assert.equal(late.lab?.due_on, opening.date);
          await selectVisitWithKeys(browser, late);
          assert.equal(
            (await browser.getByTestId('panel-lab').text()).trim(),
            `Lab not back · #22 · Dental Arts 312-555-0142 · due ${panelDue(opening.date, lateBook.date)}`,
          );
        } finally {
          await receiveTooth(chartId, '21');
          await receiveTooth(chartId, '22');
        }
      },
    );
  });

  it('at 900px the grid scrolls sideways and the page does not, with rail and panel under the grid', async () => {
    await guard(
      browser,
      'at 900px the grid scrolls sideways and the page does not, with rail and panel under the grid',
      async () => {
        await browser.setViewport(900, 900);
        await signIn();

        const scroller = browser.getByTestId('grid-scroller');
        const metrics = await scroller.evaluate((element: BrowserElement) => ({
          scrollWidth: element.scrollWidth,
          clientWidth: element.clientWidth,
          bottom: element.getBoundingClientRect().bottom + window.scrollY,
        }));
        assert.ok(
          metrics.scrollWidth > metrics.clientWidth,
          `scrollWidth ${metrics.scrollWidth} clientWidth ${metrics.clientWidth}`,
        );

        await scroller.evaluate((element: BrowserElement) => {
          element.scrollLeft = 120;
        });
        const scrollLeft = await scroller.evaluate((element: BrowserElement) => element.scrollLeft);
        assert.ok(scrollLeft > 0, `scrollLeft ${scrollLeft}`);

        const pageWidth = await browser.evaluate(() => ({
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
        }));
        assert.ok(
          pageWidth.scrollWidth <= pageWidth.innerWidth,
          `scrollWidth ${pageWidth.scrollWidth} innerWidth ${pageWidth.innerWidth}`,
        );

        const railTop = await browser
          .getByRole('complementary', { name: 'Day overview' })
          .evaluate((element: BrowserElement) => element.getBoundingClientRect().top + window.scrollY);
        const panelTop = await browser
          .getByTestId('side-panel')
          .evaluate((element: BrowserElement) => element.getBoundingClientRect().top + window.scrollY);
        assert.ok(railTop >= metrics.bottom, `rail ${railTop} grid ${metrics.bottom}`);
        assert.ok(panelTop >= metrics.bottom, `panel ${panelTop} grid ${metrics.bottom}`);
      },
    );
  });
});

describe('daybook-plan-items', () => {
  const test = bindKeyboardTests(page);

  const LINES = [
    '#20 · DEMO-RET · Bridge retainer · $1050.00',
    '#21 · DEMO-PON · Pontic · $980.00',
    '#22 · DEMO-RET · Bridge retainer · $1050.00',
    '#32 · DEMO-EXT · Extraction · $210.00',
  ];

  async function findPatient(name: string): Promise<void> {
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
    await page.press('Enter');
  }

  async function acceptOpenPlan(): Promise<string[]> {
    await findPatient('Vega');
    await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
    await page.press('c');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await page.press('a');
    await expect(page.getByTestId('menu-title')).toHaveText('Accept');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText('Accept 4 items ($3,290, patient $1,946) for Marisol Vega?');
    await page.press('y');
    await expect(page.getByTestId('chart-toast')).toContainText('Accepted 4 items for Marisol Vega');
    const chartId = await chartIdOf(page);
    assert.notEqual(chartId, '');
    const summary = await pageJson(page, `/api/charts/${chartId}/summary`);
    assert.equal(summary.ok, true);
    const ids = ((summary.body as ChartSummaryPayload).plan?.items ?? [])
      .filter((item) => itemState(item) === 'accepted')
      .map((item) => item.plan_item_id);
    assert.equal(ids.length, 4);
    const people = (await pageJson(page, '/api/people?q=Vega')).body as Array<{ display_name: string; patient_id: string | null }>;
    const patientId = people.find((person) => person.display_name.startsWith('Marisol'))?.patient_id;
    assert.ok(patientId);
    const claims = (await pageJson(page, `/api/patients/${patientId}/claims`)).body as { coverages: Array<{ coverage_id: string }> };
    const approved = await pageJson(page, `/api/patients/${patientId}/predeterminations`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: claims.coverages[0].coverage_id,
        plan_item_ids: ids,
        number: 'PD-BOOK-VIEWS',
        approved_cents: 134400,
        expires_on: '2099-12-31',
      },
    });
    assert.equal(approved.ok, true, JSON.stringify(approved.body));
    await page.press('Escape');
    await expect(page.getByTestId('chart-toast')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.getByTestId('date-label')).toBeVisible();
    return ids;
  }

  async function bookChoice(choice: string): Promise<{ planItemIds: string[]; visit: AppointmentPayload }> {
    await findPatient('Vega');
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('r');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
    assert.deepEqual(
      (await page.locator('[data-testid^="menu-row-"] .label').allTextContents()).map((text) => text.trim()),
      [
        '#20 · DEMO-RET Bridge retainer',
        '#21 · DEMO-PON Pontic',
        '#22 · DEMO-RET Bridge retainer',
        '#32 · DEMO-EXT Extraction',
        'All',
        'None',
      ],
    );
    const cursor = await page.fetchCursor();
    await page.press(choice);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const opening = await highlightedOpening(page);
    await page.press('Enter');
    const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
    const sent = JSON.parse(booking.requestBody) as { plan_item_ids?: string[] };
    const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
    const visit = await landedVisit(page, booked.appointment_id, opening);
    await expect(page.getByTestId('panel-name')).toHaveText('Marisol Vega');
    return { planItemIds: sent.plan_item_ids ?? [], visit };
  }

  test('booking attaches a chosen plan item, every open item, or none, and the panel shows the estimate', async () => {
    await signInClinician(page);
    await page.startKeyboardOnly();
    const ids = await acceptOpenPlan();

    const one = await bookChoice('b');
    assert.deepEqual(one.planItemIds, [ids[0]]);
    assert.deepEqual(
      one.visit.items.map((item) => ({
        plan_item_id: item.plan_item_id,
        procedure_id: item.procedure_id,
        code: item.code,
        label: item.label,
        target: item.target,
        fee_cents: item.fee_cents,
        patient_cents: item.patient_cents,
      })),
      [
        {
          plan_item_id: ids[0],
          procedure_id: null,
          code: 'DEMO-RET',
          label: 'Bridge retainer',
          target: '20',
          fee_cents: 105000,
          patient_cents: 21000,
        },
      ],
    );
    await expect(page.getByTestId('plan-line')).toHaveCount(1);
    await expect(page.getByTestId('plan-line')).toHaveText(LINES[0]);
    await expect(page.getByTestId('patient-estimate')).toHaveText('Patient $210.00 est.');
    await expect(page.getByTestId('patient-estimate')).toHaveAttribute('aria-label', 'Patient estimate');

    const all = await bookChoice('a');
    assert.deepEqual(all.planItemIds, ids);
    assert.deepEqual(
      all.visit.items.map((item) => [item.plan_item_id, item.code, item.label, item.target, item.fee_cents, item.patient_cents]),
      [
        [ids[0], 'DEMO-RET', 'Bridge retainer', '20', 105000, 21000],
        [ids[1], 'DEMO-PON', 'Pontic', '21', 98000, 47600],
        [ids[2], 'DEMO-RET', 'Bridge retainer', '22', 105000, 105000],
        [ids[3], 'DEMO-EXT', 'Extraction', '32', 21000, 21000],
      ],
    );
    await expect(page.getByTestId('plan-line')).toHaveCount(4);
    assert.deepEqual(
      (await page.getByTestId('plan-line').allTextContents()).map((line) => line.trim()),
      LINES,
    );
    await expect(page.getByTestId('patient-estimate')).toHaveText('Patient $1946.00 est.');

    const none = await bookChoice('n');
    assert.deepEqual(none.planItemIds, []);
    assert.deepEqual(none.visit.items, []);
    await expect(page.getByTestId('plan-line')).toHaveCount(0);
    await expect(page.getByTestId('patient-estimate')).toHaveCount(0);
    const panel = await page.getByTestId('side-panel').evaluate((element: BrowserElement) => element.textContent ?? '');
    assert.equal(panel.includes('Planned for this visit'), false);
    assert.equal(panel.includes('est.'), false);
  });
});

describe('find-late-answer', () => {
  const test = bindKeyboardTests(page);

  const PEOPLE = '/api/people?';

  const STALE_QUERY = 'Ashd';

  const SHOWN_QUERY = 'Ash';

  const FIND_TITLE = 'Find patient';

  type Person = { patient_id: string; display_name: string };

  async function peopleFor(query: string): Promise<Person[]> {
    const response = await page.request(`/api/people?q=${query}`, { headers: { cookie: `session=${await page.sessionCookie()}` } });
    assert.equal(response.ok, true);
    return (await response.json()) as Person[];
  }

  const rowNamed = (name: string) => page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name });

  test('an older people answer arriving after the newer one is shown changes neither the rows nor the person Enter opens', async () => {
    await signIn(page);
    const [highlighted] = await peopleFor(SHOWN_QUERY);
    const stale = await peopleFor(STALE_QUERY);
    assert.equal(stale.some((person) => person.patient_id === highlighted?.patient_id), false);
    const highlightedName = highlighted?.display_name ?? '';
    await page.startKeyboardOnly();
    await page.setFetchRules([{ method: 'GET', urlIncludes: `${PEOPLE}q=${STALE_QUERY}`, holdFirst: true, holdUntilReleased: true }]);
    const cursor = await page.fetchCursor();
    try {
      await page.press('/');
      await expect(page.getByTestId('menu-title')).toHaveText(FIND_TITLE);
      await page.pressText(STALE_QUERY);
      const deadline = Date.now() + waitDeadline();
      while (!(await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(`${PEOPLE}q=${STALE_QUERY}`))) {
        assert.equal(Date.now() < deadline, true, 'the held search was never requested');
        await delay(50);
      }
      await page.press('Backspace');
      await expect(page.getByTestId('menu-filter')).toHaveValue(SHOWN_QUERY);
      await expect(rowNamed(highlightedName)).toBeVisible();
      await page.releaseHold();
      await untilRequestsSettle(page);
      await expect(rowNamed(highlightedName)).toBeVisible();
      await expect(page.locator('.hi')).toContainText(highlightedName);
      await page.press('Enter');
      await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', highlighted?.patient_id ?? '');
      await expect(page.getByTestId('menu-title')).toHaveText(highlightedName);
    } finally {
      await page.releaseHold();
    }
    await page.press('Escape');
  });
});
