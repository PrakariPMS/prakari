import assert from 'node:assert/strict';

import type { DemoUserPayload, ModePayload, SessionPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay } from './chart.ts';
import { demoRole } from './demo-users.ts';
import { typeIntoFocused } from './keyboard.ts';

export type NoOpState = {
  before: UiSnapshot;
  row: DomMenuRow;
  initialToday: string | null;
};

export type ByDesignNoOpEntry = {
  reason: string;
  appliesWhen: (state: NoOpState) => boolean;
};

export const BY_DESIGN_NO_OP: Readonly<Record<string, ByDesignNoOpEntry>> = {
  'goto.schedule': {
    reason: 'Already on the plain day book',
    appliesWhen: ({ before }) =>
      !before.recallOpen && !before.weekViewOpen && before.openCards.length === 0 && !before.hash.startsWith('#chart='),
  },
  'patient.schedule': {
    reason: 'Already on the plain day book',
    appliesWhen: ({ before }) =>
      !before.recallOpen && !before.weekViewOpen && before.openCards.length === 0 && !before.hash.startsWith('#chart='),
  },
  'goto.today': {
    reason: 'Already viewing today',
    appliesWhen: ({ before, initialToday }) => initialToday !== null && before.dateValue === initialToday,
  },
  'goto.previous_visit': {
    reason: 'Selection is already at the first visit (or day has no visits)',
    appliesWhen: ({ before }) => !before.recallOpen && (before.visitCount === 0 || before.selectedVisitIndex === 0),
  },
  'goto.next_visit': {
    reason: 'Selection is already at the last visit (or day has no visits)',
    appliesWhen: ({ before }) =>
      !before.recallOpen && (before.visitCount === 0 || before.selectedVisitIndex === before.visitCount - 1),
  },
  'view.operatory': {
    reason: 'Operatory view is already active (checked)',
    appliesWhen: ({ before, row }) => row.checked && before.pressedButtons.includes('Operatory'),
  },
};

export const NOT_WALKED: Readonly<Record<string, string>> = {
  'appointment.confirm':
    'Single-step flow write (POST /api/appointments/{id}/confirm with toast undo, no confirmation prompt); skipped when enabled to keep the walk read-only, still checked when dimmed or disabled',
  'appointment.left_message':
    'Single-step flow write (POST /api/appointments/{id}/left-message with toast undo, no confirmation prompt); skipped when enabled to keep the walk read-only, still checked when dimmed or disabled',
  'appointment.arrive':
    'Single-step flow write (POST /api/appointments/{id}/arrive with toast undo, no confirmation prompt); skipped when enabled to keep the walk read-only, still checked when dimmed or disabled',
  'appointment.seat':
    'Single-step flow write (POST /api/appointments/{id}/seat with toast undo, no confirmation prompt); skipped when enabled to keep the walk read-only, still checked when dimmed or disabled',
  'appointment.check_out':
    'Single-step flow write (POST /api/appointments/{id}/check-out with toast undo, no confirmation prompt); skipped when enabled to keep the walk read-only, still checked when dimmed or disabled',
};

export type KnownDefect = {
  role: string;
  row: string;
  kind: 'inert' | 'alert' | 'forbidden' | 'denied' | 'dimmed-request' | 'write';
  description: string;
};

export const KNOWN_DEFECTS: readonly KnownDefect[] = [];

export type RoleWalkStats = {
  roleName: string;
  userId: string;
  elapsedMs: number;
  topBarButtons: number;
  accountMenuItems: number;
  homeRows: number;
  menuEnabled: number;
  menuDimmed: number;
  menuDisabled: number;
  menuSkippedNotWalked: string[];
  walkedRows: string[];
  actedRows: string[];
  byDesignNoOps: string[];
  patientSubtreeWalked: boolean;
  appointmentSubtreeWalked: boolean;
  breakGlassWalked: boolean;
};

export type DomMenuRow = {
  id: string;
  key: string;
  label: string;
  dimmed: boolean;
  disabled: boolean;
  checked: boolean;
  reasonText: string;
  needsText: string;
};

type DomTopBarControl = {
  index: number;
  testId: string;
  ariaLabel: string;
  text: string;
  disabled: boolean;
  ariaPressed: string | null;
  groupLabel: string | null;
  title: string;
};

type DomAccountMenuItem = {
  index: number;
  testId: string;
  text: string;
};

type DomHomeRow = {
  route: string;
  path: string[];
  label: string;
};

export type UiSnapshot = {
  hash: string;
  menuOpen: boolean;
  menuMode: string | null;
  menuTitle: string;
  menuCrumbs: string[];
  menuRows: string[];
  menuConfirm: boolean;
  menuDenied: string | null;
  keyListOpen: boolean;
  openCards: string[];
  toasts: string[];
  hasAppointmentToast: boolean;
  alerts: string[];
  accountMenuOpen: boolean;
  recallOpen: boolean;
  weekViewOpen: boolean;
  dateValue: string | null;
  openingFilter: string | null;
  attentionFilter: string | null;
  selectedAppointmentId: string | null;
  selectedVisitIndex: number;
  visitCount: number;
  currentPatientId: string;
  compact: boolean;
  pressedButtons: string[];
  working: boolean;
  busyElements: number;
  fetchCount: number;
  inFlight: boolean;
};

const SETTLE_TIMEOUT_MS = 8_000;
const INERT_DEADLINE_MS = 1_000;
const FETCH_CHAIN_WINDOW_MS = 500;
const QUIET_WINDOW_MS = 450;
const DIMMED_ABSENCE_MS = 500;
const POLL_MS = 25;
const WRITE_METHODS = new Set(['POST', 'PUT', 'PATCH', 'DELETE']);
const BREAK_GLASS_ROW_ID = 'break-glass';

export async function fetchDemoUsers(page: Browser): Promise<DemoUserPayload[]> {
  const response = await page.request('/api/mode');
  assert.equal(response.status, 200, `GET /api/mode returned ${response.status}`);
  const payload = (await response.json()) as ModePayload;
  assert.equal(payload.mode, 'demo', `expected demo mode, got ${payload.mode}`);
  assert.ok(payload.demo_users.length > 0, 'GET /api/mode returned no demo_users');
  return payload.demo_users;
}

async function verifySessionUser(page: Browser, expectedUserId: string, roleName: string): Promise<void> {
  const cookie = await page.sessionCookie();
  const response = await page.request('/api/session', {
    headers: { cookie: `session=${cookie}` },
  });
  assert.equal(response.status, 200, `${roleName}: GET /api/session returned ${response.status}`);
  const session = (await response.json()) as SessionPayload;
  assert.equal(session.user_id, expectedUserId, `${roleName}: signed in as unexpected user ${session.user_id}`);
}

async function snapshotUi(page: Browser): Promise<UiSnapshot> {
  return page.evaluate(() => {
    const menu = document.querySelector('[data-testid="command-menu"]');
    const rows = menu
      ? Array.from(menu.querySelectorAll('[data-testid^="menu-row-"]')).map((node) =>
          (node.getAttribute('data-testid') ?? '').slice('menu-row-'.length),
        )
      : [];
    const crumbs = menu
      ? Array.from(menu.querySelectorAll('.crumb')).map((node) => (node.textContent ?? '').trim())
      : [];
    const cardIds = ['patient-card', 'patient-merge-card', 'tasks-card', 'daily-exceptions-card', 'ledger-card', 'claims-card', 'reviews-card', 'daysheet-card', 'report-card', 'estimate-card', 'gfe-card', 'waitlist-card', 'export-card', 'record-bundle-card', 'intake-requests-card', 'api-clients-card', 'integrations-card', 'perio-history-card', 'quick-buttons-settings', 'learn-card'];
    const openCards = cardIds.filter((id) => Boolean(document.querySelector(`[data-testid="${id}"]`)));
    const appointmentToast = document.querySelector('[data-testid="appointment-toast"]');
    const toasts = Array.from(
      document.querySelectorAll('[data-testid="appointment-toast"], [data-testid="registration-toast"]'),
    ).map((node) => (node.textContent ?? '').trim());
    const alerts = Array.from(document.querySelectorAll('[role="alert"]')).map((node) =>
      (node.textContent ?? '').trim(),
    );
    const pressedButtons = Array.from(
      document.querySelectorAll<HTMLButtonElement>('[data-testid="daybook-bar"] button[aria-pressed="true"]'),
    ).map((button) => (button.getAttribute('aria-label') || button.textContent || '').replace(/\s+/g, ' ').trim());
    const selectedAppointmentId =
      document.querySelector('[data-testid="appointment-card"][aria-pressed="true"]')?.getAttribute('data-appointment-id') ??
      null;
    const domAppointmentIds = Array.from(document.querySelectorAll('[data-testid="appointment-card"]'))
      .map((node) => node.getAttribute('data-appointment-id') ?? '')
      .filter(Boolean);
    const domIdSet = new Set(domAppointmentIds);
    const dayBook = (
      globalThis as unknown as {
        __abDayBook?: { appointments?: Array<{ appointment_id: string; starts_local: string; status: string }> };
      }
    ).__abDayBook;
    const orderedVisitIds = Array.isArray(dayBook?.appointments)
      ? [...dayBook.appointments]
          .filter((card) => card.status !== 'cancelled' && domIdSet.has(card.appointment_id))
          .sort((left, right) => {
            if (left.starts_local < right.starts_local) return -1;
            if (left.starts_local > right.starts_local) return 1;
            if (left.appointment_id < right.appointment_id) return -1;
            if (left.appointment_id > right.appointment_id) return 1;
            return 0;
          })
          .map((card) => card.appointment_id)
      : domAppointmentIds;
    const selectedVisitIndex =
      selectedAppointmentId === null ? -1 : orderedVisitIds.indexOf(selectedAppointmentId);
    const rawLog = (globalThis as unknown as { __abFetchLog?: Array<{ done?: boolean }> }).__abFetchLog;
    const log = Array.isArray(rawLog) ? rawLog : [];
    return {
      hash: window.location.hash,
      menuOpen: Boolean(menu),
      menuMode: menu?.getAttribute('data-mode') ?? null,
      menuTitle: (document.querySelector('[data-testid="menu-title"]')?.textContent ?? '').trim(),
      menuCrumbs: crumbs,
      menuRows: rows,
      menuConfirm: Boolean(document.querySelector('[data-testid="menu-confirm"]')),
      menuDenied: document.querySelector('[data-testid="command-menu"] [role="status"]')?.textContent?.trim() ?? null,
      keyListOpen: Boolean(document.querySelector('[data-testid="key-list"]')),
      openCards,
      toasts,
      hasAppointmentToast: Boolean(appointmentToast),
      alerts,
      accountMenuOpen: Boolean(document.querySelector('[data-testid="account-menu"]')),
      recallOpen: Boolean(document.querySelector('[data-testid="recall-list"]')),
      weekViewOpen: Boolean(document.querySelector('[data-testid="week-view"]')),
      dateValue: document.querySelector('[data-testid="date-label"]')?.getAttribute('data-date') ?? null,
      openingFilter: document.querySelector('[data-testid="opening-filter"]')?.getAttribute('data-minutes') ?? null,
      attentionFilter: document.querySelector('[data-testid="attention-filter"]')?.getAttribute('data-queue') ?? null,
      selectedAppointmentId,
      selectedVisitIndex,
      visitCount: orderedVisitIds.length,
      currentPatientId: document.querySelector('[data-testid="current-patient"]')?.getAttribute('data-patient-id') ?? '',
      compact: Boolean(document.querySelector('.page.compact')),
      pressedButtons,
      working: document.querySelector('[data-testid="command-bar"]')?.getAttribute('data-working') === 'true',
      busyElements: document.querySelectorAll('[aria-busy="true"]').length,
      fetchCount: log.length,
      inFlight: log.some((entry) => entry.done !== true),
    };
  });
}

function sameList(left: readonly string[], right: readonly string[]): boolean {
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index += 1) {
    if (left[index] !== right[index]) return false;
  }
  return true;
}

function describeUiEffect(before: UiSnapshot, after: UiSnapshot): string | null {
  if (after.menuOpen) {
    if (!before.menuOpen) return `opened menu (${after.menuTitle})`;
    if (
      after.menuMode !== before.menuMode ||
      after.menuTitle !== before.menuTitle ||
      after.menuConfirm !== before.menuConfirm ||
      !sameList(after.menuCrumbs, before.menuCrumbs) ||
      !sameList(after.menuRows, before.menuRows)
    ) {
      return `menu frame changed (${after.menuTitle}, mode=${after.menuMode})`;
    }
  }
  if (after.hash !== before.hash) return `hash changed (${before.hash} -> ${after.hash})`;
  if (after.keyListOpen && !before.keyListOpen) return 'opened key list';
  if (!sameList(after.openCards, before.openCards) && after.openCards.length > 0) {
    return `opened card (${after.openCards.join(', ')})`;
  }
  if (after.accountMenuOpen && !before.accountMenuOpen) return 'opened account menu';
  if (after.recallOpen !== before.recallOpen) return `recall open=${String(after.recallOpen)}`;
  if (after.weekViewOpen !== before.weekViewOpen) return `week view open=${String(after.weekViewOpen)}`;
  if (!sameList(after.toasts, before.toasts) && after.toasts.length > 0) {
    return `toast (${after.toasts.join('; ')})`;
  }
  if (after.dateValue !== before.dateValue) return `date changed (${before.dateValue} -> ${after.dateValue})`;
  if (after.openingFilter !== before.openingFilter) {
    return `opening filter (${before.openingFilter} -> ${after.openingFilter})`;
  }
  if (after.attentionFilter !== before.attentionFilter) {
    return `attention filter (${before.attentionFilter} -> ${after.attentionFilter})`;
  }
  if (after.selectedAppointmentId !== before.selectedAppointmentId) {
    return `selection (${before.selectedAppointmentId} -> ${after.selectedAppointmentId})`;
  }
  if (after.currentPatientId !== before.currentPatientId) {
    return `current patient (${before.currentPatientId} -> ${after.currentPatientId})`;
  }
  if (after.compact !== before.compact) return `compact=${String(after.compact)}`;
  if (!sameList(after.pressedButtons, before.pressedButtons)) {
    return `pressed buttons (${after.pressedButtons.join(', ')})`;
  }
  return null;
}

function describeEffect(before: UiSnapshot, after: UiSnapshot): string | null {
  const ui = describeUiEffect(before, after);
  if (ui !== null) return ui;
  if (after.fetchCount > before.fetchCount) return `sent ${after.fetchCount - before.fetchCount} fetch(es)`;
  return null;
}

function hasVisibleOverlayOrChange(before: UiSnapshot, after: UiSnapshot): boolean {
  if (after.alerts.length > 0 && !sameList(after.alerts, before.alerts)) return true;
  if (after.menuDenied !== null && after.menuDenied !== before.menuDenied) return true;
  return describeUiEffect(before, after) !== null;
}

function isBusy(snap: UiSnapshot): boolean {
  return snap.working || snap.inFlight || snap.busyElements > 0;
}

async function waitForEffect(
  page: Browser,
  before: UiSnapshot,
  inertDeadlineMs = INERT_DEADLINE_MS,
): Promise<UiSnapshot> {
  const started = Date.now();
  const inertDeadline = started + inertDeadlineMs;
  const settleDeadline = started + SETTLE_TIMEOUT_MS;
  let last = await snapshotUi(page);
  let lastFetchCount = last.fetchCount;
  let fetchQuietSince: number | null = null;
  for (;;) {
    const busy = isBusy(last);
    const uiChanged = hasVisibleOverlayOrChange(before, last);
    const fetched = last.fetchCount > before.fetchCount;
    if (!busy && uiChanged) {
      return last;
    }
    if (!busy && fetched) {
      if (last.fetchCount !== lastFetchCount) {
        fetchQuietSince = null;
      } else if (fetchQuietSince === null) {
        fetchQuietSince = Date.now();
      } else if (Date.now() - fetchQuietSince >= FETCH_CHAIN_WINDOW_MS) {
        return last;
      }
    } else {
      fetchQuietSince = null;
    }
    const now = Date.now();
    if (!busy && !fetched && !uiChanged && now >= inertDeadline) {
      return last;
    }
    if (now >= settleDeadline) {
      return last;
    }
    lastFetchCount = last.fetchCount;
    await delay(POLL_MS);
    last = await snapshotUi(page);
  }
}

async function waitUntilQuiet(page: Browser, quietWindowMs = 0): Promise<UiSnapshot> {
  const deadline = Date.now() + SETTLE_TIMEOUT_MS;
  let last = await snapshotUi(page);
  let lastFetchCount = last.fetchCount;
  let quietSince: number | null = null;
  for (;;) {
    if (!isBusy(last) && last.fetchCount === lastFetchCount) {
      if (quietSince === null) quietSince = Date.now();
      if (Date.now() - quietSince >= quietWindowMs) return last;
    } else {
      quietSince = null;
    }
    if (Date.now() >= deadline) return last;
    lastFetchCount = last.fetchCount;
    await delay(POLL_MS);
    last = await snapshotUi(page);
  }
}

async function waitForDimmedAbsence(
  page: Browser,
  cursor: number,
): Promise<{ snap: UiSnapshot; sent: string[] }> {
  const started = Date.now();
  const absenceDeadline = started + DIMMED_ABSENCE_MS;
  const maxDeadline = absenceDeadline + SETTLE_TIMEOUT_MS;
  let last = await snapshotUi(page);
  for (;;) {
    const sent = apiEntries(await page.fetchLog(), cursor);
    const busy = isBusy(last);
    if (sent.length > 0 && !busy) {
      return { snap: last, sent };
    }
    const now = Date.now();
    if (!busy && now >= absenceDeadline) {
      return { snap: last, sent };
    }
    if (now >= maxDeadline) {
      return { snap: last, sent };
    }
    await delay(POLL_MS);
    last = await snapshotUi(page);
  }
}

function forbiddenEntries(log: readonly FetchEntry[], since = 0): string[] {
  return log
    .slice(since)
    .filter((entry) => entry.status === 403)
    .map((entry) => `${entry.status} ${entry.method} ${entry.url}`);
}

function apiEntries(log: readonly FetchEntry[], since: number): string[] {
  return log
    .slice(since)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

function unexpectedWriteEntries(
  log: readonly FetchEntry[],
  since = 0,
  allowSessionWrite = false,
): string[] {
  return log
    .slice(since)
    .filter((entry) => {
      if (!entry.url.includes('/api/')) return false;
      if (!WRITE_METHODS.has(entry.method.toUpperCase())) return false;
      if (allowSessionWrite) {
        const pathname = entry.url.startsWith('/') ? entry.url.split('?')[0] : new URL(entry.url).pathname;
        if (pathname === '/api/session' && (entry.method === 'POST' || entry.method === 'DELETE')) return false;
      }
      return true;
    })
    .map((entry) => `${entry.method} ${entry.url} (${entry.status})`);
}

function findKnownDefect(roleName: string, rowId: string): KnownDefect | undefined {
  return KNOWN_DEFECTS.find((entry) => entry.role === roleName && entry.row === rowId);
}

async function assertNoAlert403OrWrite(
  page: Browser,
  snap: UiSnapshot,
  sinceCursor: number,
  context: string,
  allowSessionWrite = false,
): Promise<void> {
  assert.deepEqual(snap.alerts, [], `${context}: unexpected [role="alert"]`);
  const log = await page.fetchLog();
  const denied = forbiddenEntries(log, sinceCursor);
  assert.deepEqual(denied, [], `${context}: unexpected 403 response`);
  const writes = unexpectedWriteEntries(log, sinceCursor, allowSessionWrite);
  assert.deepEqual(writes, [], `${context}: unexpected write request(s)`);
}

function maybeTriggerAsyncReload(before: UiSnapshot, after: UiSnapshot): boolean {
  return (
    after.fetchCount > before.fetchCount ||
    after.dateValue !== before.dateValue ||
    after.recallOpen !== before.recallOpen ||
    after.weekViewOpen !== before.weekViewOpen ||
    after.openingFilter !== before.openingFilter ||
    after.hash !== before.hash ||
    !sameList(after.openCards, before.openCards)
  );
}

async function readVisibleMenuRows(page: Browser): Promise<DomMenuRow[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="command-menu"] [data-testid^="menu-row-"]')).map(
      (node) => {
        const id = (node.getAttribute('data-testid') ?? '').slice('menu-row-'.length);
        const key = (node.querySelector('kbd.key')?.textContent ?? '').trim();
        const label = (node.querySelector('.label')?.textContent ?? '').replace(/\s+/g, ' ').trim();
        const disabled = node.disabled || node.classList.contains('disabled');
        const dimmed = node.classList.contains('dimmed');
        const checked = node.getAttribute('aria-pressed') === 'true' || Boolean(node.querySelector('.mark'));
        const reasonNode = node.querySelector(`[data-testid="menu-reason-${id}"]`);
        const reasonText = (reasonNode?.textContent ?? '').trim();
        const hints = Array.from(node.querySelectorAll('.hint')).map((hint) => (hint.textContent ?? '').trim());
        const needsText = hints.find((hint) => hint.startsWith('Needs ')) ?? '';
        return { id, key, label, dimmed, disabled, checked, reasonText, needsText };
      },
    ),
  );
}

async function readVisibleTopBarButtons(page: Browser): Promise<DomTopBarControl[]> {
  return page.evaluate(() => {
    const bar = document.querySelector('[data-testid="daybook-bar"]');
    if (!bar) return [];
    const buttons = Array.from(bar.querySelectorAll<HTMLButtonElement>('button')).filter((button) => {
      if (button.closest('[data-testid="account-menu"]')) return false;
      const style = getComputedStyle(button);
      if (style.display === 'none' || style.visibility === 'hidden' || button.hidden) return false;
      const box = button.getBoundingClientRect();
      return box.width > 0 && box.height > 0;
    });
    return buttons.map((button, index) => ({
      index,
      testId: button.getAttribute('data-testid') ?? '',
      ariaLabel: (button.getAttribute('aria-label') ?? '').trim(),
      text: (button.textContent ?? '').replace(/\s+/g, ' ').trim(),
      disabled: button.disabled,
      ariaPressed: button.getAttribute('aria-pressed'),
      groupLabel: button.closest('[role="group"]')?.getAttribute('aria-label') ?? null,
      title: (button.getAttribute('title') ?? '').trim(),
    }));
  });
}

async function readVisibleAccountMenuItems(page: Browser): Promise<DomAccountMenuItem[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="account-menu"] [role="menuitem"]'))
      .filter((button) => {
        const style = getComputedStyle(button);
        if (style.display === 'none' || style.visibility === 'hidden' || button.hidden) return false;
        const box = button.getBoundingClientRect();
        return box.width > 0 && box.height > 0;
      })
      .map((button, index) => ({
        index,
        testId: button.getAttribute('data-testid') ?? '',
        text: (button.textContent ?? '').replace(/\s+/g, ' ').trim(),
      })),
  );
}

function controlName(control: DomTopBarControl): string {
  return control.testId || control.ariaLabel || control.text || `button#${control.index}`;
}

async function clickTopBarButtonByIndex(page: Browser, index: number): Promise<void> {
  const marked = await page.evaluate(() => {
    const bar = document.querySelector('[data-testid="daybook-bar"]');
    if (!bar) return 0;
    const buttons = Array.from(bar.querySelectorAll<HTMLButtonElement>('button')).filter((button) => {
      if (button.closest('[data-testid="account-menu"]')) return false;
      const style = getComputedStyle(button);
      if (style.display === 'none' || style.visibility === 'hidden' || button.hidden) return false;
      const box = button.getBoundingClientRect();
      return box.width > 0 && box.height > 0;
    });
    buttons.forEach((button, idx) => button.setAttribute('data-walk-bar-index', String(idx)));
    return buttons.length;
  });
  assert.ok(index < marked, `top-bar button index ${index} out of bounds (${marked})`);
  await page.locator(`[data-testid="daybook-bar"] button[data-walk-bar-index="${index}"]`).click();
}

async function restoreBaseline(
  page: Browser,
  initialToday: string | null,
  roleName: string,
  context: string,
  requireQuietWindow = false,
): Promise<void> {
  const beforeRestoreCursor = await page.fetchCursor();
  let snap = await waitUntilQuiet(page, 0);
  let needsQuiet = requireQuietWindow;

  if (snap.hash.startsWith('#chart=')) {
    needsQuiet = true;
    await page.evaluate(() => {
      window.history.back();
    });
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const hasNotice = (await page.getByTestId('schedule-view-notice').count()) > 0;
    if (!hasNotice) {
      await expect(page.getByTestId('operatory-header').first()).toBeVisible();
    }
    snap = await waitUntilQuiet(page, QUIET_WINDOW_MS);
    await assertNoAlert403OrWrite(page, snap, beforeRestoreCursor, `${roleName} ${context} (return from chart)`);
  }

  for (let step = 0; step < 8; step += 1) {
    if (
      !snap.menuOpen &&
      !snap.keyListOpen &&
      snap.openCards.length === 0 &&
      !snap.accountMenuOpen &&
      !snap.recallOpen &&
      !snap.hasAppointmentToast
    ) {
      break;
    }
    if (snap.recallOpen || snap.openCards.length > 0) needsQuiet = true;
    await page.press('Escape');
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.openingFilter !== null) {
    needsQuiet = true;
    await page.getByTestId('opening-filter-remove').click();
    await expect(page.getByTestId('opening-filter')).toHaveCount(0);
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.attentionFilter !== null) {
    await page.getByTestId('attention-filter-remove').click();
    await expect(page.getByTestId('attention-filter')).toHaveCount(0);
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.weekViewOpen) {
    needsQuiet = true;
    await page.getByRole('button', { name: 'Day', exact: true }).click();
    await expect(page.getByTestId('week-view')).toHaveCount(0);
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.pressedButtons.some((label) => label.startsWith('Provider'))) {
    await page.getByRole('button', { name: 'Operatory', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Operatory', exact: true })).toHaveAttribute('aria-pressed', 'true');
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.compact) {
    await page.getByRole('button', { name: 'Switch to comfortable density', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Switch to compact density', exact: true })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    snap = await waitUntilQuiet(page, 0);
  }

  if (snap.pressedButtons.includes('Privacy view')) {
    await page.getByRole('button', { name: 'Privacy view', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Privacy view', exact: true })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    snap = await waitUntilQuiet(page, 0);
  }

  if (initialToday !== null && snap.dateValue !== null && snap.dateValue !== initialToday) {
    needsQuiet = true;
    await page.getByRole('button', { name: 'Today', exact: true }).click();
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', initialToday);
    snap = await waitUntilQuiet(page, 0);
  }

  if (needsQuiet || snap.fetchCount > beforeRestoreCursor) {
    snap = await waitUntilQuiet(page, QUIET_WINDOW_MS);
  }

  assert.equal(snap.menuOpen, false, `${roleName} ${context}: menu stayed open after restore`);
  assert.equal(snap.keyListOpen, false, `${roleName} ${context}: key list stayed open after restore`);
  assert.deepEqual(snap.openCards, [], `${roleName} ${context}: card stayed open after restore`);
  assert.equal(snap.accountMenuOpen, false, `${roleName} ${context}: account menu stayed open after restore`);
  assert.equal(snap.recallOpen, false, `${roleName} ${context}: recall stayed open after restore`);
  await assertNoAlert403OrWrite(page, snap, beforeRestoreCursor, `${roleName} ${context} (restore)`);
}

async function openMenuAtPath(page: Browser, pathKeys: readonly string[], roleName: string): Promise<void> {
  const snap = await waitUntilQuiet(page, 0);
  if (
    snap.menuOpen &&
    snap.menuCrumbs.length === pathKeys.length + 1 &&
    !snap.menuConfirm &&
    snap.menuMode === 'browse' &&
    snap.menuDenied === null
  ) {
    return;
  }
  if (snap.menuOpen) {
    for (let step = 0; step < 6; step += 1) {
      if (!(await snapshotUi(page)).menuOpen) break;
      await page.press('Escape');
    }
  }
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  for (const key of pathKeys) {
    const before = await waitUntilQuiet(page, 0);
    await page.press(key);
    const after = await waitForEffect(page, before);
    assert.equal(
      after.menuOpen,
      true,
      `${roleName}: menu closed while reopening path [${pathKeys.join(' ')}] at key "${key}"`,
    );
  }
}

async function walkTopBarControls(
  page: Browser,
  roleName: string,
  initialToday: string | null,
): Promise<{ buttons: number; accountItems: number }> {
  const officeCheck = await page.evaluate(() => {
    const select = document.querySelector<HTMLSelectElement>('#office-select');
    if (!select) return null;
    const style = getComputedStyle(select);
    const box = select.getBoundingClientRect();
    const visible = style.display !== 'none' && style.visibility !== 'hidden' && box.width > 0 && box.height > 0;
    return {
      visible,
      disabled: select.disabled,
      value: select.value,
      options: Array.from(select.options).map((option) => option.value),
    };
  });
  assert.ok(officeCheck && officeCheck.visible, `${roleName}: #office-select is not visible`);
  assert.equal(officeCheck.disabled, false, `${roleName}: #office-select is unexpectedly disabled`);
  assert.ok(officeCheck.options.length >= 1, `${roleName}: #office-select has no options`);
  assert.ok(officeCheck.options.includes(officeCheck.value), `${roleName}: #office-select value not in options`);

  const controls = await readVisibleTopBarButtons(page);
  assert.ok(controls.length > 0, `${roleName}: no visible top-bar buttons found`);

  const verifiedPressed = new Set<number>();
  const verifiedDisabled = new Set<number>();
  let accountItemsWalked = 0;

  for (const control of controls) {
    const label = controlName(control);
    const ctx = `${roleName} top-bar "${label}"`;

    if (control.disabled) {
      const isTodayOnToday = control.text === 'Today' && initialToday !== null;
      assert.ok(isTodayOnToday || control.title !== '', `${ctx}: disabled top-bar button has no reason`);
      if (isTodayOnToday) verifiedDisabled.add(control.index);
      continue;
    }

    if (control.ariaPressed === 'true' && control.groupLabel !== null) {
      continue;
    }

    const before = await waitUntilQuiet(page, 0);
    await clickTopBarButtonByIndex(page, control.index);
    const after = await waitForEffect(page, before);

    await assertNoAlert403OrWrite(page, after, before.fetchCount, ctx);
    assert.equal(after.menuDenied, null, `${ctx}: visible top-bar button was denied (${after.menuDenied})`);
    const effect = describeEffect(before, after);
    assert.ok(effect !== null, `${ctx}: visible top-bar button was inert`);

    if (control.testId === 'account-button') {
      assert.equal(after.accountMenuOpen, true, `${ctx}: account button did not open account menu`);
      const items = await readVisibleAccountMenuItems(page);
      assert.ok(items.length > 0, `${ctx}: account menu opened with no visible items`);
      for (const item of items) {
        const itemLabel = item.testId || item.text || `menuitem#${item.index}`;
        const itemCtx = `${roleName} account-menu "${itemLabel}"`;
        if (!(await snapshotUi(page)).accountMenuOpen) {
          await clickTopBarButtonByIndex(page, control.index);
          await expect(page.getByTestId('account-menu')).toBeVisible();
        }
        const beforeItem = await waitUntilQuiet(page, 0);
        if (item.testId !== '') {
          await page.getByTestId(item.testId).click();
        } else {
          await page.locator('[data-testid="account-menu"] [role="menuitem"]').nth(item.index).click();
        }
        const afterItem = await waitForEffect(page, beforeItem);
        await assertNoAlert403OrWrite(page, afterItem, beforeItem.fetchCount, itemCtx);
        assert.equal(afterItem.menuDenied, null, `${itemCtx}: account-menu item was denied (${afterItem.menuDenied})`);
        assert.ok(describeEffect(beforeItem, afterItem) !== null, `${itemCtx}: account-menu item was inert`);
        accountItemsWalked += 1;
        await restoreBaseline(page, initialToday, roleName, `account-menu "${itemLabel}"`, maybeTriggerAsyncReload(beforeItem, afterItem));
      }
      continue;
    }

    if (control.ariaLabel.startsWith('Previous') && initialToday !== null && after.dateValue !== initialToday) {
      const todayButton = page.getByRole('button', { name: 'Today', exact: true });
      await expect(todayButton).toBeVisible();
      const todayDisabled = await todayButton.evaluate((node) => (node as unknown as HTMLButtonElement).disabled);
      assert.equal(todayDisabled, false, `${roleName}: Today button stayed disabled after moving off today`);
      const beforeToday = await waitUntilQuiet(page, QUIET_WINDOW_MS);
      await todayButton.click();
      const afterToday = await waitForEffect(page, beforeToday);
      await assertNoAlert403OrWrite(page, afterToday, beforeToday.fetchCount, `${roleName} top-bar "Today"`);
      assert.equal(afterToday.dateValue, initialToday, `${roleName}: Today button did not return to today`);
    }

    if (control.groupLabel !== null) {
      const sibling = controls.find(
        (other) => other.groupLabel === control.groupLabel && other.ariaPressed === 'true' && other.index !== control.index,
      );
      if (sibling !== undefined) {
        const beforeRestore = await waitUntilQuiet(page, maybeTriggerAsyncReload(before, after) ? QUIET_WINDOW_MS : 0);
        await clickTopBarButtonByIndex(page, sibling.index);
        const afterRestore = await waitForEffect(page, beforeRestore);
        await assertNoAlert403OrWrite(
          page,
          afterRestore,
          beforeRestore.fetchCount,
          `${roleName} top-bar "${controlName(sibling)}"`,
        );
        const restoreEffect = describeEffect(beforeRestore, afterRestore);
        assert.ok(restoreEffect !== null, `${roleName} top-bar "${controlName(sibling)}" was inert`);
        verifiedPressed.add(sibling.index);
      }
    }

    await restoreBaseline(page, initialToday, roleName, `top-bar "${label}"`, maybeTriggerAsyncReload(before, after));
  }

  for (const control of controls) {
    if (control.ariaPressed === 'true' && control.groupLabel !== null) {
      assert.ok(
        verifiedPressed.has(control.index),
        `${roleName} top-bar "${controlName(control)}": already-pressed group button had no working sibling to verify toggle`,
      );
    }
    if (control.disabled && control.text === 'Today' && initialToday !== null) {
      assert.ok(verifiedDisabled.has(control.index), `${roleName}: Today button was not verified`);
    }
  }

  return { buttons: controls.length, accountItems: accountItemsWalked };
}

async function walkHomeOfferedRows(
  page: Browser,
  roleName: string,
  initialToday: string | null,
): Promise<number> {
  const hasNotice = (await page.getByTestId('schedule-view-notice').count()) > 0;
  if (!hasNotice) return 0;

  const rows = await page.evaluate<DomHomeRow[]>(() =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid="home-offered-row"]')).map((node) => ({
      route: node.dataset.route ?? '',
      path: (node.dataset.path ?? '').split(' ').filter(Boolean),
      label: (node.querySelector('.home-label')?.textContent ?? '').trim(),
    })),
  );
  assert.ok(rows.length > 0, `${roleName}: no home-offered-row found on no-schedule screen`);

  for (const row of rows) {
    const ctx = `${roleName} home-offered-row "${row.route}"`;
    const before = await waitUntilQuiet(page, 0);
    await page.locator(`[data-testid="home-offered-row"][data-route="${row.route}"]`).click();
    const after = await waitForEffect(page, before);
    await assertNoAlert403OrWrite(page, after, before.fetchCount, ctx);
    assert.equal(after.menuDenied, null, `${ctx}: offered home row was denied (${after.menuDenied})`);
    const effect = describeEffect(before, after);
    assert.ok(effect !== null, `${ctx}: offered home row was inert`);
    await restoreBaseline(page, initialToday, roleName, `home-offered-row "${row.route}"`, maybeTriggerAsyncReload(before, after));
  }

  return rows.length;
}

async function clearDeniedBanner(page: Browser): Promise<void> {
  const hasDenied = (await page.locator('[data-testid="command-menu"] [role="status"]').count()) > 0;
  if (!hasDenied) return;
  await page.press('ArrowDown');
  await expect(page.locator('[data-testid="command-menu"] [role="status"]')).toHaveCount(0);
}

async function pressMenuRow(page: Browser, row: DomMenuRow): Promise<void> {
  if (row.key !== '') {
    await page.press(row.key);
    return;
  }
  await page.evalScript(
    `document.querySelector('[data-testid="menu-row-${row.id.replace(/"/g, '\\"')}"]')?.scrollIntoView({ block: 'nearest' })`,
  );
  await page.getByTestId(`menu-row-${row.id}`).click();
}

function recordActed(stats: RoleWalkStats, rowId: string): void {
  if (!stats.actedRows.includes(rowId)) stats.actedRows.push(rowId);
}

async function walkBreakGlassRowIfOffered(
  page: Browser,
  roleName: string,
  initialToday: string | null,
  stats: RoleWalkStats,
): Promise<boolean> {
  const rows = await readVisibleMenuRows(page);
  const breakGlass = rows.find((candidate) => candidate.id === BREAK_GLASS_ROW_ID);
  if (breakGlass === undefined) return false;
  if (stats.breakGlassWalked) return false;

  const ctx = `${roleName} menu row "${breakGlass.id}" (${breakGlass.label})`;
  assert.equal(breakGlass.disabled, false, `${ctx}: break-glass row is unexpectedly disabled`);
  assert.equal(breakGlass.dimmed, false, `${ctx}: break-glass row is unexpectedly dimmed`);

  const before = await waitUntilQuiet(page, 0);
  await pressMenuRow(page, breakGlass);
  const after = await waitForEffect(page, before);
  await assertNoAlert403OrWrite(page, after, before.fetchCount, ctx);
  assert.equal(after.menuDenied, null, `${ctx}: break-glass row showed permission denial (${after.menuDenied})`);
  assert.equal(after.menuOpen, true, `${ctx}: break-glass row did not open reason prompt`);
  assert.equal(after.menuMode, 'select', `${ctx}: break-glass row did not open select reason form (mode=${after.menuMode})`);
  assert.equal(after.menuTitle, 'Break glass reason', `${ctx}: unexpected break-glass form title "${after.menuTitle}"`);
  assert.ok(describeEffect(before, after) !== null, `${ctx}: break-glass row did nothing`);

  stats.walkedRows.push(breakGlass.id);
  stats.menuEnabled += 1;
  stats.breakGlassWalked = true;
  recordActed(stats, breakGlass.id);
  await restoreBaseline(page, initialToday, roleName, breakGlass.id, maybeTriggerAsyncReload(before, after));
  return true;
}

async function assertMenuRowActsInCurrentState(
  page: Browser,
  roleName: string,
  pathKeys: readonly string[],
  rowId: string,
  initialToday: string | null,
  stats: RoleWalkStats,
): Promise<UiSnapshot> {
  await openMenuAtPath(page, pathKeys, roleName);
  const rows = await readVisibleMenuRows(page);
  const row = rows.find((candidate) => candidate.id === rowId);
  assert.ok(row !== undefined, `${roleName}: expected row "${rowId}" at path [${pathKeys.join(' ')}]`);
  assert.equal(row.disabled, false, `${roleName} menu row "${rowId}": unexpectedly disabled when verifying action`);
  assert.equal(row.dimmed, false, `${roleName} menu row "${rowId}": unexpectedly dimmed when verifying action`);

  const ctx = `${roleName} menu row "${row.id}" (${row.label})`;
  const before = await waitUntilQuiet(page, 0);
  const noOpEntry = BY_DESIGN_NO_OP[row.id];
  if (noOpEntry !== undefined) {
    assert.equal(
      noOpEntry.appliesWhen({ before, row, initialToday }),
      false,
      `${ctx}: state still matched BY_DESIGN_NO_OP (${noOpEntry.reason}) during active verification`,
    );
  }
  await pressMenuRow(page, row);
  const after = await waitForEffect(page, before);
  await assertNoAlert403OrWrite(page, after, before.fetchCount, ctx);
  assert.equal(after.menuDenied, null, `${ctx}: enabled row showed permission denial (${after.menuDenied})`);
  const effect = describeEffect(before, after);
  assert.ok(effect !== null, `${ctx}: enabled row did nothing outside its no-op state`);
  recordActed(stats, row.id);
  return after;
}

async function ensureVisitSelected(page: Browser, roleName: string): Promise<void> {
  const snap = await waitUntilQuiet(page, 0);
  if (snap.selectedAppointmentId !== null) return;
  assert.ok(snap.visitCount > 0, `${roleName}: no visits on screen to select`);
  const before = snap;
  await page.press('j');
  const after = await waitForEffect(page, before);
  await assertNoAlert403OrWrite(page, after, before.fetchCount, `${roleName} select visit with j`);
  assert.notEqual(after.selectedAppointmentId, null, `${roleName}: pressing j did not select a visit`);
}

async function walkMenuFrame(
  page: Browser,
  roleName: string,
  pathKeys: readonly string[],
  initialToday: string | null,
  stats: RoleWalkStats,
  ensureContext?: () => Promise<void>,
): Promise<void> {
  const walkedIds = new Set<string>();

  for (;;) {
    if (ensureContext !== undefined) await ensureContext();
    await openMenuAtPath(page, pathKeys, roleName);
    const currentRows = await readVisibleMenuRows(page);
    const row = currentRows.find((candidate) => !walkedIds.has(candidate.id));
    if (row === undefined) break;
    walkedIds.add(row.id);

    const ctx = `${roleName} menu row "${row.id}" (${row.label})`;
    stats.walkedRows.push(row.id);

    if (row.disabled) {
      assert.ok(row.reasonText.length > 0, `${ctx}: disabled row has no reason text`);
      stats.menuDisabled += 1;
      continue;
    }

    if (row.dimmed) {
      assert.ok(
        row.needsText.startsWith('Needs '),
        `${ctx}: permission-dimmed row missing "Needs ..." text (got "${row.needsText}")`,
      );
      await clearDeniedBanner(page);
      await waitUntilQuiet(page, 0);
      const cursor = await page.fetchCursor();
      await pressMenuRow(page, row);
      const status = page.locator('[data-testid="command-menu"] [role="status"]');
      await expect(status).toBeVisible();
      const statusText = (await status.text()).trim();
      assert.ok(
        statusText.includes(row.needsText),
        `${ctx}: status line "${statusText}" did not include "${row.needsText}"`,
      );
      const { snap: afterDimmed, sent } = await waitForDimmedAbsence(page, cursor);
      const defect = findKnownDefect(roleName, row.id);
      if (defect?.kind === 'dimmed-request') {
        assert.ok(
          sent.length > 0,
          `${ctx}: known defect (${defect.description}) no longer reproduces; delete from KNOWN_DEFECTS`,
        );
      } else {
        assert.deepEqual(sent, [], `${ctx}: dimmed row sent /api/ request(s)`);
      }
      await assertNoAlert403OrWrite(page, afterDimmed, cursor, ctx);
      const walkedBreakGlass = await walkBreakGlassRowIfOffered(page, roleName, initialToday, stats);
      if (!walkedBreakGlass) {
        await clearDeniedBanner(page);
      }
      stats.menuDimmed += 1;
      continue;
    }

    if (Object.hasOwn(NOT_WALKED, row.id)) {
      stats.menuSkippedNotWalked.push(row.id);
      continue;
    }

    stats.menuEnabled += 1;
    const before = await waitUntilQuiet(page, 0);
    await pressMenuRow(page, row);
    let after = await waitForEffect(page, before);
    if (after.hash.startsWith('#chart=') && after.hash !== before.hash) {
      await expect(page.getByTestId('chart')).toBeVisible();
      after = await waitUntilQuiet(page, QUIET_WINDOW_MS);
    }

    const defect = findKnownDefect(roleName, row.id);
    if (defect !== undefined) {
      assertKnownDefectReproduces(defect, before, after, await page.fetchLog(), ctx);
      await restoreBaseline(page, initialToday, roleName, row.id, maybeTriggerAsyncReload(before, after));
      continue;
    }

    await assertNoAlert403OrWrite(page, after, before.fetchCount, ctx);
    assert.equal(after.menuDenied, null, `${ctx}: enabled row showed permission denial (${after.menuDenied})`);

    const openedBrowseSubmenu =
      after.menuOpen &&
      after.menuMode === 'browse' &&
      !after.menuConfirm &&
      after.menuCrumbs.length > before.menuCrumbs.length &&
      after.menuRows.length > 0;

    if (openedBrowseSubmenu) {
      assert.ok(row.key !== '', `${ctx}: submenu row has no key`);
      recordActed(stats, row.id);
      const childEnsure =
        row.id === 'appointment'
          ? async () => {
              if (ensureContext !== undefined) await ensureContext();
              await ensureVisitSelected(page, roleName);
            }
          : ensureContext;
      if (row.id === 'appointment') stats.appointmentSubtreeWalked = true;
      await walkMenuFrame(page, roleName, [...pathKeys, row.key], initialToday, stats, childEnsure);
      await restoreBaseline(page, initialToday, roleName, row.id, maybeTriggerAsyncReload(before, after));
      continue;
    }

    const effect = describeEffect(before, after);
    if (effect === null) {
      const noOpEntry = BY_DESIGN_NO_OP[row.id];
      assert.ok(
        noOpEntry !== undefined && noOpEntry.appliesWhen({ before, row, initialToday }),
        noOpEntry === undefined
          ? `${ctx}: enabled row did nothing (not in BY_DESIGN_NO_OP)`
          : `${ctx}: enabled row did nothing outside its BY_DESIGN_NO_OP state (${noOpEntry.reason})`,
      );
      stats.byDesignNoOps.push(row.id);

      if (row.id === 'patient.schedule') {
        await assertMenuRowActsInCurrentState(page, roleName, ['g'], 'goto.recall', initialToday, stats);
        await waitUntilQuiet(page, QUIET_WINDOW_MS);
        const afterSchedule = await assertMenuRowActsInCurrentState(
          page,
          roleName,
          ['p'],
          'patient.schedule',
          initialToday,
          stats,
        );
        assert.equal(afterSchedule.recallOpen, false, `${ctx}: patient.schedule did not leave recall list`);
        await restoreBaseline(page, initialToday, roleName, 'patient.schedule active check', true);
        continue;
      }

      await restoreBaseline(page, initialToday, roleName, row.id, maybeTriggerAsyncReload(before, after));
      continue;
    }

    recordActed(stats, row.id);

    if (row.id === 'goto.next' && initialToday !== null && after.dateValue !== initialToday) {
      await waitUntilQuiet(page, QUIET_WINDOW_MS);
      const afterToday = await assertMenuRowActsInCurrentState(page, roleName, ['g'], 'goto.today', initialToday, stats);
      assert.equal(afterToday.dateValue, initialToday, `${roleName} menu row "goto.today": did not return to today`);
      await restoreBaseline(page, initialToday, roleName, 'goto.today active check', true);
      continue;
    }

    if (row.id === 'goto.recall' && after.recallOpen) {
      await waitUntilQuiet(page, QUIET_WINDOW_MS);
      const afterSchedule = await assertMenuRowActsInCurrentState(
        page,
        roleName,
        ['g'],
        'goto.schedule',
        initialToday,
        stats,
      );
      assert.equal(afterSchedule.recallOpen, false, `${roleName} menu row "goto.schedule": did not leave recall list`);
      await restoreBaseline(page, initialToday, roleName, 'goto.schedule active check', true);
      continue;
    }

    if (row.id === 'view.provider' && after.pressedButtons.some((label) => label.startsWith('Provider'))) {
      const afterOperatory = await assertMenuRowActsInCurrentState(
        page,
        roleName,
        ['v'],
        'view.operatory',
        initialToday,
        stats,
      );
      assert.ok(
        afterOperatory.pressedButtons.includes('Operatory'),
        `${roleName} menu row "view.operatory": did not return to Operatory view`,
      );
      await restoreBaseline(page, initialToday, roleName, 'view.operatory active check', false);
      continue;
    }

    if (row.id === 'goto.next_visit') {
      if (after.visitCount >= 2 && after.selectedVisitIndex === 0) {
        const afterSecond = await assertMenuRowActsInCurrentState(
          page,
          roleName,
          ['g'],
          'goto.next_visit',
          initialToday,
          stats,
        );
        assert.equal(
          afterSecond.selectedVisitIndex,
          1,
          `${roleName} menu row "goto.next_visit": second press did not advance to second visit`,
        );
      }
      continue;
    }

    await restoreBaseline(page, initialToday, roleName, row.id, maybeTriggerAsyncReload(before, after));
  }
}

function assertKnownDefectReproduces(
  defect: KnownDefect,
  before: UiSnapshot,
  after: UiSnapshot,
  log: readonly FetchEntry[],
  ctx: string,
): void {
  const hint = `${ctx}: known defect (${defect.description}) no longer reproduces; delete from KNOWN_DEFECTS`;
  if (defect.kind === 'inert') {
    assert.equal(describeEffect(before, after), null, hint);
    return;
  }
  if (defect.kind === 'alert') {
    assert.ok(after.alerts.length > 0, hint);
    return;
  }
  if (defect.kind === 'forbidden') {
    assert.ok(forbiddenEntries(log, before.fetchCount).length > 0, hint);
    return;
  }
  if (defect.kind === 'denied') {
    assert.notEqual(after.menuDenied, null, hint);
    return;
  }
  if (defect.kind === 'write') {
    assert.ok(unexpectedWriteEntries(log, before.fetchCount).length > 0, hint);
  }
}

async function clearVisitSelectionIfNeeded(page: Browser, initialToday: string | null): Promise<void> {
  if (initialToday === null) return;
  const snap = await waitUntilQuiet(page, 0);
  if (snap.selectedAppointmentId === null) return;
  await page.getByRole('button', { name: 'Previous day', exact: true }).click();
  await page
    .getByTestId('date-label')
    .matches(`result.found && result.node.getAttribute('data-date') !== ${JSON.stringify(initialToday)}`);
  await waitUntilQuiet(page, QUIET_WINDOW_MS);
  await page.getByRole('button', { name: 'Today', exact: true }).click();
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', initialToday);
  await waitUntilQuiet(page, QUIET_WINDOW_MS);
}

async function findFirstPatient(page: Browser, roleName: string): Promise<string> {
  const before = await waitUntilQuiet(page, 0);
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('f');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'a');
  const firstHit = page
    .locator('[data-testid^="menu-row-find."]:not([data-testid$=".provider-error"])')
    .first();
  await expect(firstHit).toBeVisible();
  await page.press('Enter');
  await page
    .getByTestId('current-patient')
    .matches("result.found && (result.node.getAttribute('data-patient-id') || '') !== ''");
  const after = await waitUntilQuiet(page, QUIET_WINDOW_MS);
  await assertNoAlert403OrWrite(page, after, before.fetchCount, `${roleName} find patient "a"`);
  assert.ok(after.currentPatientId !== '', `${roleName}: Find did not set current patient`);
  return after.currentPatientId;
}

async function signInThroughPicker(page: Browser, user: DemoUserPayload): Promise<string | null> {
  await page.open('/');
  const button = demoRole(page, user.role_name);
  await expect(button).toBeVisible();
  await button.click();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  const settled = await waitUntilQuiet(page, QUIET_WINDOW_MS);
  await verifySessionUser(page, user.user_id, user.role_name);
  const hasNotice = (await page.getByTestId('schedule-view-notice').count()) > 0;
  if (hasNotice) {
    await expect(page.getByTestId('home-offered-row').first()).toBeVisible();
  } else {
    await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  }
  const afterLoad = await waitUntilQuiet(page, QUIET_WINDOW_MS);
  await assertNoAlert403OrWrite(page, afterLoad, 0, `${user.role_name} sign-in`, true);
  return settled.dateValue ?? afterLoad.dateValue;
}

export async function walkRole(page: Browser, user: DemoUserPayload): Promise<RoleWalkStats> {
  const started = Date.now();
  await page.reset();
  const initialToday = await signInThroughPicker(page, user);
  const initialSnap = await waitUntilQuiet(page, 0);
  const hasVisitsOnScreen = initialSnap.visitCount > 0;

  const stats: RoleWalkStats = {
    roleName: user.role_name,
    userId: user.user_id,
    elapsedMs: 0,
    topBarButtons: 0,
    accountMenuItems: 0,
    homeRows: 0,
    menuEnabled: 0,
    menuDimmed: 0,
    menuDisabled: 0,
    menuSkippedNotWalked: [],
    walkedRows: [],
    actedRows: [],
    byDesignNoOps: [],
    patientSubtreeWalked: false,
    appointmentSubtreeWalked: false,
    breakGlassWalked: false,
  };

  const topBar = await walkTopBarControls(page, user.role_name, initialToday);
  stats.topBarButtons = topBar.buttons;
  stats.accountMenuItems = topBar.accountItems;
  stats.homeRows = await walkHomeOfferedRows(page, user.role_name, initialToday);

  await openMenuAtPath(page, [], user.role_name);
  const rootRows = await readVisibleMenuRows(page);
  const findRow = rootRows.find((row) => row.id === 'find');
  const canFind = findRow !== undefined && !findRow.dimmed && !findRow.disabled;
  await restoreBaseline(page, initialToday, user.role_name, 'before root menu walk', false);

  await walkMenuFrame(page, user.role_name, [], initialToday, stats);
  await restoreBaseline(page, initialToday, user.role_name, 'after root menu walk', false);

  if (hasVisitsOnScreen && !stats.appointmentSubtreeWalked) {
    await ensureVisitSelected(page, user.role_name);
    stats.appointmentSubtreeWalked = true;
    await walkMenuFrame(page, user.role_name, ['a'], initialToday, stats, () =>
      ensureVisitSelected(page, user.role_name),
    );
    await restoreBaseline(page, initialToday, user.role_name, 'after appointment menu walk', false);
  }

  if (hasVisitsOnScreen) {
    assert.equal(
      stats.appointmentSubtreeWalked,
      true,
      `${user.role_name}: appointment subtree was not walked despite visits on screen`,
    );
  }

  if (canFind) {
    await clearVisitSelectionIfNeeded(page, initialToday);
    await findFirstPatient(page, user.role_name);
    stats.patientSubtreeWalked = true;
    await walkMenuFrame(page, user.role_name, ['p'], initialToday, stats, async () => {
      const snap = await waitUntilQuiet(page, 0);
      if (snap.currentPatientId === '') await findFirstPatient(page, user.role_name);
    });
    await restoreBaseline(page, initialToday, user.role_name, 'after patient menu walk', false);
  }

  for (const rowId of stats.byDesignNoOps) {
    assert.ok(
      stats.actedRows.includes(rowId),
      `${user.role_name}: row "${rowId}" was only seen as a by-design no-op and never proven to act`,
    );
  }

  const finalSnap = await waitUntilQuiet(page, QUIET_WINDOW_MS);
  await assertNoAlert403OrWrite(page, finalSnap, 0, `${user.role_name} end-of-walk`, true);

  stats.elapsedMs = Date.now() - started;
  return stats;
}

export async function walkRolesForShard(
  page: Browser,
  shardIndex: number,
  shardTotal: number,
  runSubtest: (name: string, fn: () => Promise<void>) => Promise<void>,
): Promise<RoleWalkStats[]> {
  const users = await fetchDemoUsers(page);
  const results: RoleWalkStats[] = [];
  for (let index = 0; index < users.length; index += 1) {
    if (index % shardTotal !== shardIndex) continue;
    const user = users[index];
    await runSubtest(user.role_name, async () => {
      const stats = await walkRole(page, user);
      results.push(stats);
      console.error(
        `[role-walk] ${stats.roleName}: ${(stats.elapsedMs / 1000).toFixed(1)}s | topBar=${stats.topBarButtons}+acct=${stats.accountMenuItems} home=${stats.homeRows} menu(enabled=${stats.menuEnabled} dimmed=${stats.menuDimmed} disabled=${stats.menuDisabled} skipped=[${stats.menuSkippedNotWalked.join(',')}]) noOp=[${stats.byDesignNoOps.join(',')}] patient=${String(stats.patientSubtreeWalked)} appt=${String(stats.appointmentSubtreeWalked)} breakGlass=${String(stats.breakGlassWalked)}`,
      );
    });
  }
  return results;
}
