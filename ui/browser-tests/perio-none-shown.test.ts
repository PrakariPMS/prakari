import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartSummaryPayload } from '../src/lib/api/types.ts';
import { recallDay } from '../src/lib/chart/banner.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, guard, type FetchEntry } from './browser.ts';
import { chartIdOf, openChartAsClinician, pageJson } from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-perio-none-shown', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Leilani Kahale';
const FIRST_EXAM_PATIENT = 'Owen Mbeki';
const NO_CLEANUP = () => [];
const HELD_SENTENCE = 'Send or discard the unsaved readings first (Ctrl+Space r u).';
const HELD_NOTICE = '1 reading not saved. Keep probing to send it again, or Ctrl+Space r u. Leaving this chart loses it.';
const NETWORK_DOWN = [{ method: 'POST', urlIncludes: '/commands', failRequest: true, skipBodyIncludes: '"undo"' }];

const SHOWN_EXAM_ROWS = [
  { id: 'record.finish', menu: 'r', title: 'Record', key: 's', label: 'Finish exam', reason: 'No perio exam to finish.' },
  { id: 'record.revise', menu: 'r', title: 'Record', key: 'v', label: 'Revise perio values', reason: 'No perio exam to revise.' },
  { id: 'record.exam_error', menu: 'r', title: 'Record', key: 'x', label: 'Exam entered in error', reason: 'No perio exam to mark.' },
  { id: 'view.compare', menu: 'v', title: 'View', key: 'm', label: 'Compare with previous exam', reason: 'No perio exam to compare.' },
  { id: 'view.compare_graph', menu: 'v', title: 'View', key: 'l', label: 'Comparison graph', reason: 'No perio exam to compare.' },
  { id: 'view.export_perio', menu: 'v', title: 'View', key: 'j', label: 'Export perio exam (JSON)', reason: 'No perio exam to export.' },
  { id: 'view.print_exam', menu: 'v', title: 'View', key: 'x', label: 'Print exam report', reason: 'No perio exam to print.' },
  { id: 'view.exam_versions', menu: 'v', title: 'View', key: 'v', label: 'Exam version history', reason: 'No perio exam to inspect.' },
] as const;

type ContextMenuRowState = {
  id: string;
  label: string;
  dimmed: boolean;
  disabled: boolean;
  active: boolean;
  hints: string[];
};

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, NO_CLEANUP));
}

function apiPosts(entries: readonly FetchEntry[]): string[] {
  return entries.filter((entry) => entry.method === 'POST' && entry.url.includes('/api/')).map((entry) => `${entry.method} ${entry.url}`);
}

async function statusText(): Promise<string> {
  const status = page.getByTestId('chart-status');
  if ((await status.count()) === 0) return '';
  return status.text();
}

async function openKahalePerio(keyboardOnly = true): Promise<{ today: string; examOn: string }> {
  await openChartAsClinician(page, PATIENT);
  await page.waitForPermissions();
  await expect(page.getByTestId('chart-patient')).toContainText(PATIENT);
  if (keyboardOnly) await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  const today = (await page.getByTestId('chart-history').attribute('data-date')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const chartId = await chartIdOf(page);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(response.ok, true);
  const exams = (response.body as ChartSummaryPayload).perio_exams;
  assert.ok(exams.length > 0);
  const examOn = exams[0]?.exam_on ?? '';
  assert.match(examOn, /^\d{4}-\d{2}-\d{2}$/);
  assert.notEqual(examOn, today);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  return { today, examOn };
}

async function openMenu(key: 'r' | 'v', title: string): Promise<void> {
  await pressSequence(page, ['Control+Space', key]);
  await expect(page.getByTestId('menu-title')).toHaveText(title);
}

async function assertKeyLeavesMenu(title: string, key: string): Promise<void> {
  const before = await statusText();
  const cursor = await page.fetchCursor();
  await page.press(key);
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  assert.equal(await statusText(), before);
  assert.deepEqual(apiPosts((await page.fetchLog()).slice(cursor)), []);
}

test('on the New exam view the shown-exam perio rows are disabled with their reasons and their keys do nothing, while Stage and Staging evidence open, and a past exam enables them again', async () => {
  const { today, examOn } = await openKahalePerio();
  for (const row of SHOWN_EXAM_ROWS) {
    await openMenu(row.menu, row.title);
    const listed = page.getByTestId(`menu-row-${row.id}`);
    await expect(listed).toBeVisible();
    await expect(listed).toContainText(row.label);
    await expect(listed).toHaveAttribute('disabled', '');
    await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveText(row.reason);
    await assertKeyLeavesMenu(row.title, row.key);
  }

  await openMenu('r', 'Record');
  const stage = page.getByTestId('menu-row-record.stage');
  await expect(stage).toBeVisible();
  await expect(stage).toContainText('Stage and grade');
  await stage.matches("result.found && !result.node.hasAttribute('disabled')");
  await expect(page.getByTestId('menu-reason-record.stage')).toHaveCount(0);
  const stageCursor = await page.fetchCursor();
  const stageStatus = await statusText();
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Stage');
  assert.equal(await statusText(), stageStatus);
  assert.deepEqual(apiPosts((await page.fetchLog()).slice(stageCursor)), []);
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);

  await openMenu('v', 'View');
  const evidence = page.getByTestId('menu-row-view.staging_evidence');
  await expect(evidence).toBeVisible();
  await expect(evidence).toContainText('Staging evidence');
  await evidence.matches("result.found && !result.node.hasAttribute('disabled')");
  await expect(page.getByTestId('menu-reason-view.staging_evidence')).toHaveCount(0);
  const evidenceCursor = await page.fetchCursor();
  const evidenceStatus = await statusText();
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText(`Staging evidence · ${PATIENT} · ${recallDay(examOn, today)} exam`);
  assert.equal(await statusText(), evidenceStatus);
  assert.deepEqual(apiPosts((await page.fetchLog()).slice(evidenceCursor)), []);
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  await expect(page.getByTestId('perio-exam-date')).toContainText('Exam ');
  await expect(page.getByTestId('perio-exam-date')).not.toContainText('New exam');
  await expect(page.getByTestId('perio-readonly')).toBeVisible();
  for (const row of SHOWN_EXAM_ROWS) {
    await openMenu(row.menu, row.title);
    const listed = page.getByTestId(`menu-row-${row.id}`);
    await expect(listed).toBeVisible();
    await expect(listed).toContainText(row.label);
    await listed.matches("result.found && !result.node.hasAttribute('disabled')");
    await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveCount(0);
  }
});

it('on the New exam view the perio cell menu lists Revise and Exam entered in error disabled with their reasons, and Enter and a click do nothing', async () => {
  await guard(page, 'perio cell menu on the New exam view', async () => {
    await openChartAsClinician(page, PATIENT);
    await page.waitForPermissions();
    await expect(page.getByTestId('chart-patient')).toContainText(PATIENT);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
    const before = await statusText();
    await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
    const menu = page.getByTestId('chart-context-menu');
    await expect(menu).toBeVisible();
    assert.deepEqual(await readContextMenuRows(), [
      {
        id: 'record.revise',
        label: 'Revise perio values',
        dimmed: true,
        disabled: true,
        active: false,
        hints: ['No perio exam to revise.'],
      },
      {
        id: 'record.exam_error',
        label: 'Exam entered in error',
        dimmed: true,
        disabled: true,
        active: false,
        hints: ['No perio exam to mark.'],
      },
    ]);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    await expect(menu).toBeVisible();
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal(await statusText(), before);
    await menu.locator('[data-row="record.revise"]').click();
    await expect(menu).toBeVisible();
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await menu.locator('[data-row="record.exam_error"]').click();
    await expect(menu).toBeVisible();
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal(await statusText(), before);
    assert.deepEqual(apiPosts((await page.fetchLog()).slice(cursor)), []);
    await page.press('Escape');
    await expect(menu).toHaveCount(0);
  });
});

async function holdReadingOnNewExam(today: string): Promise<void> {
  await untilRequestsSettle(page);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), '3 db');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-DB')).toBeFocused();
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(HELD_NOTICE);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  await page.press('Escape');
  await expect(page.locator('[data-testid^="perio-site-"]:focus')).toHaveCount(0);
}

async function assertNoPrompt(cursor: number): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('menu-confirm')).toHaveCount(0);
  await expect(page.getByTestId('menu-input-confirm')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveText(HELD_SENTENCE);
  assert.deepEqual(apiPosts((await page.fetchLog()).slice(cursor)), []);
}

async function discardHeldReading(today: string, patient = PATIENT): Promise<void> {
  await pressSequence(page, ['Control+Space', 'r', 'u', 'd']);
  await confirmWithY(page, 'Discard readings', `Discard 1 unsaved reading for ${patient}? It may already be saved; the chart is read again.`);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expect(page.getByTestId('chart-patient')).toContainText(patient);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  await untilRequestsSettle(page);
}

async function openFirstExamPerio(): Promise<{ today: string }> {
  await openChartAsClinician(page, FIRST_EXAM_PATIENT);
  await page.waitForPermissions();
  await expect(page.getByTestId('chart-patient')).toContainText(FIRST_EXAM_PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  const today = (await page.getByTestId('chart-history').attribute('data-date')) ?? '';
  assert.match(today, /^\d{4}-\d{2}-\d{2}$/);
  const chartId = await chartIdOf(page);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(response.ok, true);
  assert.deepEqual((response.body as ChartSummaryPayload).perio_exams, []);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(today)}`);
  return { today };
}

test('with a reading held on the New exam view Finish, Revise and Exam entered in error stay enabled and show the send-or-discard sentence, while the shown-exam View rows stay disabled, and discarding the reading disables the three again', async () => {
  const { today } = await openKahalePerio();
  try {
    await holdReadingOnNewExam(today);
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'r')) {
      await openMenu(row.menu, row.title);
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toContainText(row.label);
      await listed.matches("result.found && !result.node.hasAttribute('disabled')");
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveCount(0);
      const cursor = await page.fetchCursor();
      await page.press(row.key);
      await assertNoPrompt(cursor);
    }
    await openMenu('v', 'View');
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'v')) {
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toContainText(row.label);
      await expect(listed).toHaveAttribute('disabled', '');
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveText(row.reason);
    }
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'v')) {
      await assertKeyLeavesMenu('View', row.key);
    }
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveText('Chart');
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await discardHeldReading(today);
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'r')) {
      await openMenu(row.menu, row.title);
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toHaveAttribute('disabled', '');
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveText(row.reason);
      await assertKeyLeavesMenu(row.title, row.key);
    }
  } finally {
    await page.setFetchRules([]);
  }
});

test('with a reading held on a first exam Finish, Revise and Exam entered in error stay enabled and show the send-or-discard sentence, while the shown-exam View rows stay disabled, and discarding the reading disables the three again', async () => {
  const { today } = await openFirstExamPerio();
  try {
    await holdReadingOnNewExam(today);
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'r')) {
      await openMenu(row.menu, row.title);
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toContainText(row.label);
      await listed.matches("result.found && !result.node.hasAttribute('disabled')");
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveCount(0);
      const cursor = await page.fetchCursor();
      await page.press(row.key);
      await assertNoPrompt(cursor);
    }
    await openMenu('v', 'View');
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'v')) {
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toContainText(row.label);
      await expect(listed).toHaveAttribute('disabled', '');
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveText(row.reason);
    }
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'v')) {
      await assertKeyLeavesMenu('View', row.key);
    }
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveText('Chart');
    await page.press('Escape');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await discardHeldReading(today, FIRST_EXAM_PATIENT);
    for (const row of SHOWN_EXAM_ROWS.filter((item) => item.menu === 'r')) {
      await openMenu(row.menu, row.title);
      const listed = page.getByTestId(`menu-row-${row.id}`);
      await expect(listed).toBeVisible();
      await expect(listed).toHaveAttribute('disabled', '');
      await expect(page.getByTestId(`menu-reason-${row.id}`)).toHaveText(row.reason);
      await assertKeyLeavesMenu(row.title, row.key);
    }
  } finally {
    await page.setFetchRules([]);
  }
});

it('with a reading held on the New exam view the perio cell menu lists Revise and Exam entered in error enabled, choosing each shows the send-or-discard sentence and opens no prompt, and discarding disables both again', async () => {
  await guard(page, 'held reading on the New exam cell menu', async () => {
    const { today } = await openKahalePerio(false);
    try {
      await holdReadingOnNewExam(today);
      const enabled = [
        {
          id: 'record.revise',
          label: 'Revise perio values',
          dimmed: false,
          disabled: false,
          active: true,
          hints: [],
        },
        {
          id: 'record.exam_error',
          label: 'Exam entered in error',
          dimmed: false,
          disabled: false,
          active: false,
          hints: [],
        },
      ];
      await page.getByTestId('perio-site-3-DB').click({ button: 'right' });
      const menu = page.getByTestId('chart-context-menu');
      await expect(menu).toBeVisible();
      assert.deepEqual(await readContextMenuRows(), enabled);
      const reviseCursor = await page.fetchCursor();
      await menu.locator('[data-row="record.revise"]').click();
      await expect(menu).toHaveCount(0);
      await assertNoPrompt(reviseCursor);
      await page.getByTestId('perio-site-3-DB').click({ button: 'right' });
      await expect(menu).toBeVisible();
      assert.deepEqual(await readContextMenuRows(), enabled);
      const errorCursor = await page.fetchCursor();
      await menu.locator('[data-row="record.exam_error"]').click();
      await expect(menu).toHaveCount(0);
      await assertNoPrompt(errorCursor);
      await discardHeldReading(today);
      await page.getByTestId('perio-site-3-DB').click({ button: 'right' });
      await expect(menu).toBeVisible();
      assert.deepEqual(await readContextMenuRows(), [
        {
          id: 'record.revise',
          label: 'Revise perio values',
          dimmed: true,
          disabled: true,
          active: false,
          hints: ['No perio exam to revise.'],
        },
        {
          id: 'record.exam_error',
          label: 'Exam entered in error',
          dimmed: true,
          disabled: true,
          active: false,
          hints: ['No perio exam to mark.'],
        },
      ]);
    } finally {
      await page.setFetchRules([]);
    }
  });
});

async function readContextMenuRows(): Promise<ContextMenuRowState[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid="chart-context-menu"] [data-testid="context-row"]')).map((row) => ({
      id: row.getAttribute('data-row') ?? '',
      label: row.querySelector('.label')?.textContent?.trim() ?? '',
      dimmed: row.classList.contains('dimmed'),
      disabled: row instanceof HTMLButtonElement && row.disabled,
      active: row.getAttribute('data-active') === 'true',
      hints: Array.from(row.querySelectorAll('.hint')).map((hint) => hint.textContent?.trim() ?? ''),
    })),
  );
}
