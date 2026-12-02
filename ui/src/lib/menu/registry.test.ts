import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { chartHandlers, chartRegistry, chartRun, chartViewRegistry, IMAGE, PERIO_EXAM_ERROR, PERIO_REVISE, RECORD, REFERRAL_SEND } from './chart.ts';
import type { ChartActions } from './chart.ts';
import { lint, menuScreen, openRoot, pressMenu, rows, summon } from './model.ts';
import type { Entry, Handlers, MenuContext, MenuOverlay, Provider, Registry } from './model.ts';
import {
  guards,
  handlersFor,
  mergeUnique,
  RECALL_ALREADY_BOOKED,
  registry,
  scheduleHotkeys,
  scheduleRegistry,
  scheduleRootTitle,
  scheduleRun,
} from './registry.ts';
import type { ScheduleActions } from './registry.ts';
import { NO_REPORTS, NO_WORKLISTS, REPORT_PERMISSIONS } from './reports.ts';
import { ROLE_TEMPLATE_PERMISSIONS } from './roleTemplates.ts';
import { shellRun } from './shell.ts';

function entry(key: string, label: string): Entry {
  return { key, glyph: 'x', label };
}

const noop = () => {};
const noActions = { write: noop, signOut: noop, clearPatient: noop, togglePrivacy: noop,
  registerPatient: noop,
  addInsurance: noop,
  verifyCoverage: noop,
  recordPredetermination: noop,
  requestPredetermination: noop,
  bookEmergencyVisit: noop,
  showPatientCard: noop,
  updatePersonDetails: noop,
  setProviderOfRecord: noop,
  setTreatmentFollowUpOwner: noop,
  setRecallPlan: noop,
  setPatientReferral: noop,
  setOutreachStop: noop,
  manageCommunication: noop,
  recordFollowUpCall: noop,
  manageForms: noop,
  mergePatient: noop,
  showLedger: noop,
  manageMembership: noop,
  postLedgerCharges: noop,
  takeLedgerPayment: noop,
  setUpLedgerPaymentPlan: noop,
  endLedgerPaymentPlan: noop,
  refundLedger: noop,
  unapplyLedger: noop,
  applyLedgerCredit: noop,
  waiveLedgerFee: noop,
  reverseLedgerRow: noop,
  printStatement: noop,
  printFamilyStatement: noop,
  showDaySheet: noop,
  printDaySheet: noop,
  chooseDaySheetDay: noop,
  showReports: noop,
  showWorklists: noop,
  chooseReportPeriod: noop,
  chooseReportFilter: noop,
  drillReportRow: noop,
  reportBack: noop,
  openReportPatient: noop,
  printReport: noop,
  exportReport: noop,
  depositFunds: noop,
  closeBooks: noop,
  reopenBooks: noop,
  showCloseHistory: noop,
  showMonthClose: noop,
  importRemittance: noop,
  showClaims: noop,
  newClaim: noop,
  attachClaim: noop,
  submitClaim: noop,
  postClaimEob: noop,
  recoupClaim: noop,
  unpostClaim: noop,
  closeClaim: noop,
  refuseClaim: noop,
  discardClaim: noop,
  replaceClaim: noop,
  fixClaim: noop,
  showReviews: noop,
  reviewUse: noop,
  flagUse: noop,
  undoReview: noop,
  showUsers: noop,
  showSessions: noop,
  setUpSecondFactor: noop,
  setFee: noop,
  setIdleLock: noop,
  showReferralSources: noop,
  showLabs: noop,
  setPracticePolicies: noop,
  exportPractice: noop,
  setOnlineBookingRule: noop,
  showApiClients: noop,
  showIntegrations: noop,
  showWaitlist: noop,
  showRecordBundle: noop,
  showIntakeRequests: noop,
  showEstimate: noop,
  printEstimate: noop,
  correctAnnualMax: noop,
  setProviderNetwork: noop,
  giveGoodFaith: noop,
  printGoodFaith: noop,
};
const people: Provider = () => [];
const scheduleActions = new Proxy({}, { get: () => noop }) as ScheduleActions;
const chartActions = new Proxy({}, { get: () => noop }) as ChartActions;

function mergedHandlers() {
  return handlersFor(
    { ...shellRun(noActions), ...scheduleRun(scheduleActions), ...chartRun(chartActions) },
    { people },
  );
}

function dayBookHandlers() {
  return handlersFor({ ...shellRun(noActions), ...scheduleRun(scheduleActions) }, { people });
}

function chartScreenHandlers() {
  return handlersFor({ ...shellRun(noActions), ...chartRun(chartActions) }, { people });
}

describe('merged registry', () => {
  it('keeps each part in order when merging', () => {
    const merged = mergeUnique<Entry>('menu row', { b: entry('b', 'B'), a: entry('a', 'A') }, { c: entry('c', 'C') });
    assert.deepEqual(Object.keys(merged), ['b', 'a', 'c']);
  });

  it('fails when two parts define the same id', () => {
    assert.throws(
      () => mergeUnique<Entry>('menu row', { find: entry('f', 'Find') }, { find: entry('x', 'Other') }),
      /menu row find is defined twice/,
    );
  });

  it('passes lint with every handler set and the schedule hotkeys', () => {
    assert.deepEqual(lint(registry, mergedHandlers(), Object.values(scheduleHotkeys)), []);
  });

  it('holds every schedule row and every chart row once', () => {
    assert.deepEqual(Object.keys(registry), [
      ...Object.keys(scheduleRegistry),
      ...Object.keys(chartViewRegistry),
      ...Object.keys(chartRegistry),
    ]);
  });

  it('roots every chart row under record', () => {
    const chartIds = Object.keys(chartRegistry);
    assert.equal(chartIds[0], RECORD);
    assert.ok(chartIds.every((id) => id === RECORD || id.startsWith(`${RECORD}.`)));
    assert.equal(registry['record.plan.crown.gold']?.key, 'g');
  });

  it('shows record on the chart and not on the schedule root', () => {
    const handlers = mergedHandlers();
    const onSchedule = rows(registry, '', { permissions: [], screen: 'schedule' }, handlers);
    const onChart = rows(registry, '', { permissions: [], screen: 'chart' }, handlers);
    assert.equal(
      onSchedule.some((row) => row.id === RECORD),
      false,
    );
    assert.equal(
      onChart.some((row) => row.id === RECORD),
      true,
    );
  });

  it('lists the same root rows on every screen that the screen can use', () => {
    const handlers = mergedHandlers();
    const ids = (screen: string) => rows(registry, '', { permissions: [], screen }, handlers).map((row) => row.id);
    assert.deepEqual(ids('schedule'), ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout']);
    assert.deepEqual(ids('chart'), ['find', 'patient', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout', 'record']);
  });

  it('lists the undo row at the root of every screen only once an undoable action is tracked', () => {
    const handlers = mergedHandlers();
    const ids = (screen: string, undoAvailable: boolean) =>
      rows(registry, '', { permissions: [], screen, undoAvailable }, handlers).map((row) => row.id);
    assert.equal(ids('schedule', false).includes('undo'), false);
    assert.equal(ids('chart', false).includes('undo'), false);
    assert.deepEqual(ids('schedule', true), ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'undo', 'signout']);
    assert.deepEqual(ids('chart', true), ['find', 'patient', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'undo', 'signout', 'record']);
    assert.equal(registry.undo?.key, 'u');
  });

  it('binds no bare key to the undo row and runs the undo handler when summoned', () => {
    assert.equal(scheduleHotkeys.u, undefined);
    const ctx: MenuContext = { permissions: [], screen: 'chart', undoAvailable: true };
    assert.deepEqual(summon(registry, 'undo', ctx, mergedHandlers()), { type: 'run', name: 'undo_last' });
    assert.deepEqual(summon(registry, 'undo', { ...ctx, undoAvailable: false }, mergedHandlers()), {
      type: 'unavailable',
    });
  });

  it('refuses to summon a row whose ancestor guard fails on this screen', () => {
    const handlers = mergedHandlers();
    const onSchedule: MenuContext = { permissions: ['chart.record'], screen: 'schedule' };
    const onChart: MenuContext = { permissions: ['chart.record'], screen: 'chart' };
    assert.deepEqual(summon(registry, 'record.plan', onSchedule, handlers), { type: 'unavailable' });
    assert.deepEqual(summon(registry, 'record.plan.crown.gold', onSchedule, handlers), { type: 'unavailable' });
    assert.deepEqual(summon(registry, 'record.plan', onChart, handlers), { type: 'open', menuId: 'record.plan' });
    assert.deepEqual(summon(registry, 'record.plan.crown.gold', onChart, handlers), {
      type: 'run',
      name: 'record_chart',
    });
  });

  it('disables booking from recall with the reason when the highlighted patient already has a visit', () => {
    const handlers = mergedHandlers();
    const book = (recallBookable: boolean | null) =>
      rows(registry, 'recall', { permissions: ['schedule.book'], screen: 'schedule', recallOpen: true, recallBookable }, handlers).find(
        (row) => row.id === 'recall.book',
      );
    assert.equal(book(true)?.disabled, undefined);
    assert.equal(book(false)?.disabled, true);
    assert.equal(book(false)?.reason, RECALL_ALREADY_BOOKED);
    assert.equal(book(null), undefined);
  });

  it('registers each guard name once across the schedule and the chart', () => {
    const names = [...Object.keys(guards.when), ...Object.keys(guards.checked)];
    assert.equal(new Set(names).size, names.length);
    assert.ok('chart:open' in guards.when);
    assert.ok('visit:selected' in guards.when);
  });
});

function reachableEntries(base: string, ctx: MenuContext, handlers: Handlers): Entry[] {
  const found: Entry[] = [];
  const visit = (menuId: string): void => {
    for (const row of rows(registry, menuId, ctx, handlers)) {
      const entry = registry[row.id];
      if (entry === undefined) continue;
      found.push(entry);
      visit(row.id);
    }
  };
  visit(base);
  return found;
}

function unregistered(entries: readonly Entry[], handlers: Handlers): string[] {
  const missing: string[] = [];
  for (const entry of entries) {
    if (entry.run !== undefined && !(entry.run in handlers.run)) missing.push(`run ${entry.run}`);
    if (entry.alt !== undefined && !(entry.alt.run in handlers.run)) missing.push(`alt.run ${entry.alt.run}`);
    if (entry.provider !== undefined && !(entry.provider in handlers.provider)) missing.push(`provider ${entry.provider}`);
    if (entry.when !== undefined && !(entry.when in handlers.when)) missing.push(`when ${entry.when}`);
    if (entry.checked !== undefined && !(entry.checked in handlers.checked)) missing.push(`checked ${entry.checked}`);
  }
  return missing;
}

describe('per-screen registry', () => {
  const scheduleCtx: MenuContext = {
    permissions: [],
    screen: 'schedule',
    selection: 'visit',
    recallOpen: true,
    undoAvailable: true,
    span: 'week',
    openingMinutes: 30,
    current: {
      patientId: 'p',
      chartId: 'c',
      name: 'A',
      chartNumber: '1',
      nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-01-01' },
    },
    allowedActions: ['confirm', 'arrive', 'seat', 'check_out', 'reschedule', 'no_show', 'cancel'],
  };

  it('registers every name a row on the day book can reach', () => {
    const handlers = dayBookHandlers();
    const entries = reachableEntries('', scheduleCtx, handlers);
    assert.ok(entries.length > 30);
    assert.deepEqual(unregistered(entries, handlers), []);
    assert.equal(entries.some((entry) => entry.run === 'record_chart'), false);
  });

  it('registers every name a row on the chart can reach from the root', () => {
    const handlers = chartScreenHandlers();
    for (const screen of ['chart', 'perio']) {
      const entries = reachableEntries('', { permissions: [], screen, primaryOffered: true, undoAvailable: true }, handlers);
      assert.ok(entries.length > 8);
      assert.deepEqual(unregistered(entries, handlers), []);
      assert.equal(entries.some((entry) => entry.run === 'goto_today'), false);
      assert.equal(entries.some((entry) => entry.run === 'mark_arrived'), false);
    }
  });

  it('registers every name a row reachable from the record subtree needs on the chart', () => {
    const handlers = chartScreenHandlers();
    const entries = reachableEntries(RECORD, { permissions: [], screen: 'chart' }, handlers);
    assert.ok(entries.length > 3);
    assert.deepEqual(unregistered(entries, handlers), []);
  });

  it('registers every name a row on the home screen can reach and hides schedule-only rows', () => {
    const handlers = dayBookHandlers();
    for (const permissions of [[], ['patient.view']]) {
      const entries = reachableEntries('', { permissions, officePermissions: permissions, screen: 'home', undoAvailable: true }, handlers);
      assert.ok(entries.length > 5);
      assert.deepEqual(unregistered(entries, handlers), []);
      assert.equal(entries.some((entry) => entry.run === 'goto_today'), false);
      assert.equal(entries.some((entry) => entry.run === 'view_operatory'), false);
      assert.equal(entries.some((entry) => entry.run === 'find_opening_30'), false);
      assert.equal(entries.some((entry) => entry.run === 'mark_arrived'), false);
      assert.equal(entries.some((entry) => entry.run === 'record_chart'), false);
    }
  });

  it('shows view.privacy on schedule, on home only with patient.view, and never on chart', () => {
    const handlers = mergedHandlers();
    const viewIds = (screen: string, permissions: readonly string[]) =>
      rows(registry, 'view', { permissions, officePermissions: permissions, screen }, handlers).map((row) => row.id);
    const rootIds = (screen: string, permissions: readonly string[]) =>
      rows(registry, '', { permissions, officePermissions: permissions, screen }, handlers).map((row) => row.id);

    assert.equal(viewIds('schedule', []).includes('view.privacy'), true);
    assert.equal(viewIds('chart', ['patient.view']).includes('view.privacy'), false);
    assert.deepEqual(viewIds('home', ROLE_TEMPLATE_PERMISSIONS.own), ['view.privacy']);
    assert.deepEqual(viewIds('home', ROLE_TEMPLATE_PERMISSIONS.acc), ['view.privacy']);
    assert.equal(rootIds('home', ROLE_TEMPLATE_PERMISSIONS.own).includes('view'), true);
    assert.equal(rootIds('home', ROLE_TEMPLATE_PERMISSIONS.acc).includes('view'), true);
    assert.deepEqual(viewIds('home', ROLE_TEMPLATE_PERMISSIONS.it), []);
    assert.equal(rootIds('home', ROLE_TEMPLATE_PERMISSIONS.it).includes('view'), false);
    assert.deepEqual(
      summon(registry, 'view.privacy', { permissions: ROLE_TEMPLATE_PERMISSIONS.it, screen: 'home' }, handlers),
      { type: 'unavailable' },
    );
    assert.deepEqual(
      summon(registry, 'view.privacy', { permissions: ROLE_TEMPLATE_PERMISSIONS.own, screen: 'home' }, handlers),
      { type: 'run', name: 'toggle_privacy' },
    );
  });

  it('flags a row that is reachable on a screen without its handler', () => {
    const handlers = chartScreenHandlers();
    const entries = reachableEntries('', scheduleCtx, handlers);
    assert.ok(unregistered(entries, handlers).includes('run goto_today'));
    assert.ok(unregistered(entries, handlers).includes('alt.run open_day'));
  });

  it('passes per-screen lint for every screen including authored alt variants', () => {
    const all = mergedHandlers();
    const screens = [
      { name: 'schedule', ctx: scheduleCtx, handlers: dayBookHandlers() },
      { name: 'chart', ctx: { permissions: [], screen: 'chart', primaryOffered: true, undoAvailable: true }, handlers: chartScreenHandlers() },
      { name: 'perio', ctx: { permissions: [], screen: 'perio', primaryOffered: true, undoAvailable: true }, handlers: chartScreenHandlers() },
      { name: 'home', ctx: { permissions: ['patient.view'], officePermissions: ['patient.view'], screen: 'home', undoAvailable: true }, handlers: dayBookHandlers() },
    ];
    assert.deepEqual(lint(registry, all, Object.values(scheduleHotkeys), screens), []);
  });

  it('wires authored alt variants on goto.today and patient.details with independent permissions', () => {
    const handlers = dayBookHandlers();
    const gotoToday = rows(registry, 'goto', scheduleCtx, handlers).find((row) => row.id === 'goto.today');
    assert.equal(gotoToday?.alt?.label, 'Open a day…');
    assert.equal(gotoToday?.alt?.run, 'open_day');
    assert.equal(gotoToday?.alt?.dimmed, false);
    assert.deepEqual(summon(registry, 'goto.today', scheduleCtx, handlers, true), {
      type: 'run',
      name: 'open_day',
      alt: true,
    });

    const ownerCtx: MenuContext = {
      ...scheduleCtx,
      permissions: ROLE_TEMPLATE_PERMISSIONS.own,
      officePermissions: ROLE_TEMPLATE_PERMISSIONS.own,
    };
    const ownerDetails = rows(registry, 'patient', ownerCtx, handlers).find((row) => row.id === 'patient.details');
    assert.equal(ownerDetails?.dimmed, false);
    assert.equal(ownerDetails?.alt?.label, 'Update details');
    assert.equal(ownerDetails?.alt?.dimmed, true);
    assert.equal(ownerDetails?.alt?.permission, 'patient.edit');
    assert.deepEqual(summon(registry, 'patient.details', ownerCtx, handlers, true), {
      type: 'denied',
      permission: 'patient.edit',
    });

    const fdCtx: MenuContext = {
      ...scheduleCtx,
      permissions: ROLE_TEMPLATE_PERMISSIONS.fd,
      officePermissions: ROLE_TEMPLATE_PERMISSIONS.fd,
    };
    const fdDetails = rows(registry, 'patient', fdCtx, handlers).find((row) => row.id === 'patient.details');
    assert.equal(fdDetails?.alt?.dimmed, false);
    assert.deepEqual(summon(registry, 'patient.details', fdCtx, handlers, true), {
      type: 'run',
      name: 'update_person_details',
      alt: true,
    });
  });
});

const TOOTH_CARD = 'view.tooth';
const STAGING_EVIDENCE = 'view.staging_evidence';

describe('permission scope of every schedule row', () => {
  type Scope = { anywhere: string[]; office: string[] };
  const anywhere = (...permissions: string[]): Scope => ({ anywhere: permissions, office: [] });
  const office = (...permissions: string[]): Scope => ({ anywhere: [], office: permissions });
  const SCOPES: Record<string, Scope> = {
    find: anywhere('patient.view'),
    'patient.chart': anywhere('chart.view'),
    'patient.book': office('schedule.book'),
    'patient.book_plan': office('schedule.book'),
    'patient.emergency': office('schedule.book'),
    'patient.next': anywhere('schedule.view'),
    'patient.schedule': anywhere('schedule.view'),
    'patient.register': anywhere('patient.edit', 'patient.view'),
    'patient.insurance': anywhere('patient.edit'),
    'patient.verify_coverage': anywhere('patient.edit', 'patient.view'),
    'patient.predetermination': anywhere('patient.edit', 'claim.view', 'chart.view'),
    'patient.predetermination_request': anywhere('patient.edit', 'patient.view', 'chart.view'),
    'patient.details': anywhere('patient.view'),
    'patient.update': anywhere('patient.edit', 'patient.view'),
    'patient.provider': { anywhere: ['patient.edit'], office: ['schedule.view'] },
    'patient.follow_up_owner': anywhere('patient.edit', 'patient.view'),
    'patient.recall_plan': anywhere('patient.edit', 'patient.view'),
    'patient.referral': anywhere('patient.edit', 'patient.view'),
    'patient.outreach': anywhere('patient.edit', 'schedule.view'),
    'patient.follow_up': anywhere('patient.edit', 'schedule.view', 'patient.view'),
    'patient.ledger': anywhere('money.view_ledger'),
    'patient.membership': anywhere('money.view_ledger', 'patient.view'),
    'patient.claims': anywhere('claim.view'),
    'patient.estimate': anywhere('chart.view'),
    'patient.communication': anywhere('patient.edit', 'patient.view'),
    'patient.forms': anywhere('patient.edit', 'patient.view'),
    'patient.merge': anywhere('patient.merge', 'patient.view'),
    'goto.schedule': anywhere('schedule.view'),
    'goto.recall': anywhere('schedule.view'),
    'goto.waitlist': anywhere('schedule.view'),
    'goto.tasks': anywhere('schedule.view'),
    'goto.intake_requests': { anywhere: ['patient.edit'], office: ['schedule.book'] },
    'goto.chart': anywhere('chart.view'),
    'goto.attention': office('schedule.view'),
    'goto.unscheduled': { anywhere: ['schedule.view'], office: ['schedule.book'] },
    'dayend.sheet': office('report.production', 'report.financial'),
    'dayend.deposit': office('money.deposit', 'report.production', 'report.financial'),
    'dayend.close': anywhere('money.close_period'),
    'dayend.reopen': anywhere('money.close_period'),
    'dayend.close_history': anywhere('report.financial'),
    'dayend.month_close': anywhere('report.financial'),
    'appointment.confirm': office('schedule.book'),
    'appointment.left_message': office('schedule.book'),
    'appointment.arrive': office('schedule.flow'),
    'appointment.seat': office('schedule.flow'),
    'appointment.check_out': office('schedule.flow'),
    'appointment.reschedule': office('schedule.book'),
    'appointment.try_in': office('schedule.book'),
    'appointment.lab_contact': { anywhere: ['patient.edit', 'schedule.view'], office: [] },
    'appointment.provider_late': office('schedule.book'),
    'appointment.book_next_recall': office('schedule.book'),
    'appointment.good_faith_estimate': { anywhere: ['patient.view'], office: ['schedule.book'] },
    'appointment.scan_card': anywhere('patient.edit', 'patient.view'),
    'appointment.deposit': office('money.receive'),
    'appointment.no_show': office('schedule.book'),
    'appointment.cancel': office('schedule.book'),
    'gfe.give': { anywhere: ['patient.view'], office: ['schedule.book'] },
    'recall.book': office('schedule.book'),
    'recall.outcome': anywhere('patient.edit', 'schedule.view'),
    'ledger.charge': office('money.charge'),
    'ledger.payment': office('money.receive'),
    'ledger.payment_plan': office('money.receive'),
    'ledger.end_payment_plan': office('money.receive'),
    'ledger.refund': office('money.refund'),
    'ledger.unapply': office('money.receive'),
    'ledger.apply_credit': office('money.receive'),
    'ledger.waive_fee': anywhere('money.close_period'),
    'ledger.reverse': office('money.reverse_own'),
    'claims.new': anywhere('claim.prepare'),
    'claims.attach': anywhere('claim.prepare'),
    'claims.submit': anywhere('claim.prepare'),
    'claims.eob': office('claim.adjudicate'),
    'claims.recoup': office('claim.post_payment'),
    'claims.unpost': office('claim.post_payment'),
    'claims.close': office('claim.adjudicate'),
    'claims.discard': anywhere('claim.prepare'),
    'claims.amend': anywhere('claim.prepare'),
    'claims.fix': anywhere('chart.correct_own'),
    'goto.reviews': anywhere('breakglass.review'),
    'goto.record_bundle': anywhere('security.audit_view', 'patient.view', 'claim.view'),
    'goto.import': anywhere('claim.adjudicate', 'claim.post_payment'),
    'reviews.review': anywhere('breakglass.review'),
    'reviews.flag': anywhere('breakglass.review'),
    'reviews.undo': anywhere('breakglass.review'),
    'setup.close_day': office('setup.catalog', 'schedule.view'),
    'setup.users': anywhere('users.manage'),
    'setup.sessions': anywhere('users.manage'),
    'setup.fees': anywhere('setup.catalog'),
    'setup.dhmo_plan': anywhere('setup.catalog'),
    'setup.provider_network': anywhere('setup.catalog'),
    'setup.idle_lock': anywhere('security.admin'),
    'setup.referral_sources': anywhere('setup.catalog', 'patient.view'),
    'setup.labs': anywhere('setup.catalog'),
    'setup.referral_providers': anywhere('setup.catalog'),
    'setup.policies': anywhere('setup.catalog'),
    'setup.export': anywhere('phi.export'),
    'setup.online_booking': office('setup.catalog', 'schedule.view'),
    'setup.api_clients': anywhere('security.admin'),
    'setup.integrations': anywhere('setup.office'),
    [IMAGE]: { anywhere: ['chart.record', 'chart.view'], office: ['schedule.view'] },
    [REFERRAL_SEND]: { anywhere: ['plan.write', 'chart.view'], office: ['schedule.view'] },
    [TOOTH_CARD]: anywhere('chart.view'),
    [STAGING_EVIDENCE]: anywhere('chart.view'),
    [PERIO_REVISE]: anywhere('chart.correct_own', 'chart.view'),
    [PERIO_EXAM_ERROR]: anywhere('chart.correct_own', 'chart.view'),
    'estimate.correct_max': anywhere('patient.edit', 'patient.view', 'chart.view'),
    'tasks.open': anywhere('schedule.view'),
    'tasks.new': anywhere('patient.edit', 'patient.view'),
    'tasks.complete': anywhere('patient.edit'),
    'tasks.reassign': anywhere('patient.edit'),
    'tasks.snooze': anywhere('patient.edit'),
    'tasks.reopen': anywhere('patient.edit'),
    'tasks.cancel': anywhere('patient.edit'),
  };
  const openCtx: MenuContext = {
    permissions: [],
    screen: 'schedule',
    selection: 'visit',
    recallOpen: true,
    recallBookable: true,
    ledgerOpen: true,
    claimsOpen: true,
    reviewsOpen: true,
    reviewActions: ['review', 'flag'],
    reviewUndoable: true,
    daySheetOpen: true,
    estimateOpen: true,
    goodFaithOpen: true,
    tasksOpen: true,
    taskActions: ['complete', 'assign', 'snooze', 'reopen', 'cancel'],
    current: {
      patientId: 'p',
      chartId: 'c',
      name: 'A',
      chartNumber: '1',
      nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-01-01' },
    },
  };
  const scoped: Registry = {
    ...scheduleRegistry,
    [IMAGE]: chartRegistry[IMAGE],
    [REFERRAL_SEND]: chartRegistry[REFERRAL_SEND],
    [TOOTH_CARD]: chartViewRegistry[TOOTH_CARD],
    [STAGING_EVIDENCE]: chartViewRegistry[STAGING_EVIDENCE],
    [PERIO_REVISE]: chartRegistry[PERIO_REVISE],
    [PERIO_EXAM_ERROR]: chartRegistry[PERIO_EXAM_ERROR],
  };
  const guarded = Object.keys(scoped).filter((id) => {
    const row = scoped[id];
    return row.permission !== undefined || row.alsoNeeds !== undefined || row.needsAtOffice !== undefined;
  });
  const parentOf = (id: string) => (id.includes('.') ? id.slice(0, id.lastIndexOf('.')) : '');
  const rowFor = (id: string, permissions: string[], officePermissions: string[]) => {
    const onPerio = id === PERIO_REVISE || id === PERIO_EXAM_ERROR;
    const onChart = id === IMAGE || id === REFERRAL_SEND || id === TOOTH_CARD || id === STAGING_EVIDENCE || onPerio;
    const screen = onPerio ? 'perio' : onChart ? 'chart' : 'schedule';
    const context = { ...openCtx, screen, hasPerioExam: true, teeth: [14], permissions, officePermissions };
    const handlers = onChart ? chartScreenHandlers() : dayBookHandlers();
    const found = rows(onChart ? registry : scheduleRegistry, parentOf(id), context, handlers).find((row) => row.id === id);
    if (found === undefined) throw new Error(`row ${id} is not listed`);
    return found;
  };

  it('lists a scope for exactly the rows that need a permission', () => {
    assert.deepEqual([...guarded].sort(), Object.keys(SCOPES).sort());
  });

  it('declares each permission of each row at the scope the server checks it', () => {
    for (const id of guarded) {
      const row = scoped[id];
      const declared: Scope = {
        anywhere: [...(row.permission === undefined ? [] : [row.permission]), ...(row.alsoNeeds ?? [])].sort(),
        office: [...(row.needsAtOffice ?? [])].sort(),
      };
      assert.deepEqual(declared, { anywhere: [...SCOPES[id].anywhere].sort(), office: [...SCOPES[id].office].sort() }, id);
    }
  });

  it('dims an office-scoped permission held only elsewhere, naming it, and enables an anywhere permission held only elsewhere', () => {
    for (const id of guarded) {
      const everywhere = SCOPES[id].anywhere;
      const scoped = SCOPES[id].office;
      const all = [...everywhere, ...scoped];
      assert.equal(rowFor(id, all, all).dimmed, false, id);
      for (const permission of everywhere) {
        const without = all.filter((held) => held !== permission);
        const row = rowFor(id, without, without);
        assert.deepEqual([id, row.dimmed, row.permission], [id, true, permission]);
      }
      for (const permission of scoped) {
        const row = rowFor(id, all, all.filter((held) => held !== permission));
        assert.deepEqual([id, row.dimmed, row.permission], [id, true, permission]);
      }
      assert.equal(rowFor(id, all, scoped).dimmed, false, id);
    }
  });
});

describe('reports row permission guard', () => {
  const reportsRow = (permissions: string[], officePermissions: string[] = []) =>
    rows(registry, '', { permissions, officePermissions, screen: 'schedule' }, dayBookHandlers()).find(
      (row) => row.id === 'reports',
    );

  it('disables reports with the no-reports sentence when the user holds none of the report permissions', () => {
    for (const held of [[], ['setup.office'], ['patient.view']]) {
      const row = reportsRow(held, held);
      assert.deepEqual([row?.disabled, row?.reason], [true, NO_REPORTS], JSON.stringify(held));
      assert.deepEqual(summon(registry, 'reports', { permissions: held, officePermissions: held, screen: 'schedule' }, dayBookHandlers()), {
        type: 'unavailable',
      });
    }
  });

  it('enables reports when the user holds any report permission at any office', () => {
    for (const held of [
      ['report.production'],
      ['report.own_production'],
      ['report.financial'],
      ['claim.view'],
      ['schedule.view'],
      ['security.audit_view'],
      ['report.production', 'claim.view'],
    ]) {
      const row = reportsRow(held, []);
      assert.deepEqual([row?.disabled, row?.dimmed], [undefined, false], JSON.stringify(held));
      assert.deepEqual(summon(registry, 'reports', { permissions: held, officePermissions: [], screen: 'schedule' }, dayBookHandlers()), {
        type: 'run',
        name: 'show_reports',
      });
    }
  });
});

describe('worklists row permission guard', () => {
  const worklistsRow = (permissions: string[]) =>
    rows(registry, 'goto', { permissions, officePermissions: permissions, screen: 'schedule' }, dayBookHandlers()).find(
      (row) => row.id === 'goto.worklists',
    );

  it('disables worklists with the no-worklists sentence unless the user holds claim.view or schedule.view', () => {
    for (const held of [[], ['report.production'], ['report.financial']]) {
      const row = worklistsRow(held);
      assert.deepEqual([row?.disabled, row?.reason], [true, NO_WORKLISTS], JSON.stringify(held));
      assert.deepEqual(summon(registry, 'goto.worklists', { permissions: held, officePermissions: held, screen: 'schedule' }, dayBookHandlers()), {
        type: 'unavailable',
      });
    }
    for (const held of [['claim.view'], ['schedule.view']]) {
      const row = worklistsRow(held);
      assert.deepEqual([row?.disabled, row?.dimmed], [undefined, false], JSON.stringify(held));
      assert.deepEqual(summon(registry, 'goto.worklists', { permissions: held, officePermissions: held, screen: 'schedule' }, dayBookHandlers()), {
        type: 'run',
        name: 'show_worklists',
      });
    }
  });
});

function parseRustPermissions(): {
  allPermissions: Set<string>;
  templates: Record<string, string[]>;
  operations: Set<string>;
} {
  const source = readFileSync(new URL('../../../../src/permissions.rs', import.meta.url), 'utf8');
  const variantToName = new Map<string, string>();
  for (const match of source.matchAll(/Permission::([A-Za-z0-9_]+)\s*=>\s*"([^"]+)"/g)) {
    variantToName.set(match[1], match[2]);
  }
  const constToKey = new Map<string, string>();
  for (const match of source.matchAll(/pub const ([A-Z0-9_]+): &str = "([^"]+)";/g)) {
    constToKey.set(match[1], match[2]);
  }
  const templatesStart = source.indexOf('pub const ROLE_TEMPLATES: &[RoleTemplate] = &[');
  const templatesEnd = source.indexOf('pub(crate) fn seed_role_templates', templatesStart);
  const templatesBlock = source.slice(templatesStart, templatesEnd);
  const templates: Record<string, string[]> = {};
  for (const match of templatesBlock.matchAll(/RoleTemplate\s*\{[\s\S]*?key:\s*("([^"]+)"|([A-Z0-9_]+)),[\s\S]*?permissions:\s*&\[([\s\S]*?)\],/g)) {
    const key = match[2] ?? constToKey.get(match[3] ?? '') ?? '';
    const permissions = [...match[4].matchAll(/Permission::([A-Za-z0-9_]+)/g)].map((entry) => {
      const name = variantToName.get(entry[1]);
      if (name === undefined) throw new Error(`unknown Permission variant ${entry[1]}`);
      return name;
    });
    templates[key] = permissions;
  }
  const operations = new Set<string>();
  const mapBlock = source.slice(
    source.indexOf('pub const PERMISSION_MAP:'),
    source.indexOf('pub const INTERNAL_READS:'),
  );
  for (const match of mapBlock.matchAll(/\(\s*"([a-z0-9_]+)"\s*,\s*Permission::/g)) {
    operations.add(match[1]);
  }
  for (const reportFile of ['production.rs', 'denials.rs', 'payer_variance.rs', 'unconfirmed.rs', 'close_history.rs', 'month_close.rs']) {
    const reportSource = readFileSync(new URL(`../../../../src/reports/${reportFile}`, import.meta.url), 'utf8');
    const nameMatch = reportSource.match(/const NAME: &str = "([^"]+)";/);
    if (nameMatch) operations.add(nameMatch[1]);
  }
  return { allPermissions: new Set(variantToName.values()), templates, operations };
}

describe('every role template against root, patient, goto and dayend rows', () => {
  const WITH_CURRENT: MenuContext['current'] = {
    patientId: 'p',
    chartId: 'c',
    name: 'A',
    chartNumber: '1',
    nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-01-01' },
  };
  const GOTO_VIEW_ROWS = ['goto.today', 'goto.next', 'goto.previous', 'goto.office', 'goto.next_visit', 'goto.previous_visit'];

  const EXPECTED_ENABLED: Readonly<Record<string, { root: readonly string[]; patient: readonly string[]; goto: readonly string[]; dayend: readonly string[] }>> = {
    own: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.chart', 'patient.next', 'patient.schedule', 'patient.details', 'patient.ledger', 'patient.membership', 'patient.claims', 'patient.estimate', 'patient.merge', 'patient.clear'],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.reviews', 'goto.record_bundle', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: ['dayend.sheet', 'dayend.close', 'dayend.reopen', 'dayend.close_history', 'dayend.month_close'],
    },
    dds: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: [
        'patient.chart',
        'patient.book',
        'patient.book_plan',
        'patient.emergency',
        'patient.next',
        'patient.schedule',
        'patient.register',
        'patient.insurance',
        'patient.verify_coverage',
        'patient.predetermination',
        'patient.predetermination_request',
        'patient.details',
        'patient.update',
        'patient.provider',
        'patient.follow_up_owner',
        'patient.recall_plan',
        'patient.referral',
        'patient.outreach',
        'patient.follow_up',
        'patient.ledger',
        'patient.membership',
        'patient.claims',
        'patient.estimate',
        'patient.communication',
        'patient.forms',
        'patient.clear',
      ],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.intake_requests', 'goto.attention', 'goto.unscheduled', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    hyg: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.chart', 'patient.book', 'patient.book_plan', 'patient.emergency', 'patient.next', 'patient.schedule', 'patient.details', 'patient.estimate', 'patient.clear'],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.unscheduled', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    ef: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.chart', 'patient.next', 'patient.schedule', 'patient.details', 'patient.estimate', 'patient.clear'],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    ast: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.chart', 'patient.next', 'patient.schedule', 'patient.details', 'patient.estimate', 'patient.clear'],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    fd: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: [
        'patient.book',
        'patient.book_plan',
        'patient.emergency',
        'patient.next',
        'patient.schedule',
        'patient.register',
        'patient.insurance',
        'patient.verify_coverage',
        'patient.details',
        'patient.update',
        'patient.provider',
        'patient.follow_up_owner',
        'patient.recall_plan',
        'patient.referral',
        'patient.outreach',
        'patient.follow_up',
        'patient.ledger',
        'patient.membership',
        'patient.claims',
        'patient.communication',
        'patient.forms',
        'patient.clear',
      ],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.intake_requests', 'goto.attention', 'goto.unscheduled', 'goto.worklists', 'goto.office', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    bil: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: [
        'patient.next',
        'patient.schedule',
        'patient.register',
        'patient.insurance',
        'patient.verify_coverage',
        'patient.details',
        'patient.update',
        'patient.provider',
        'patient.follow_up_owner',
        'patient.recall_plan',
        'patient.referral',
        'patient.outreach',
        'patient.follow_up',
        'patient.ledger',
        'patient.membership',
        'patient.claims',
        'patient.communication',
        'patient.forms',
        'patient.clear',
      ],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.worklists', 'goto.import', 'goto.office', 'goto.next_visit', 'goto.previous_visit'],
      dayend: ['dayend.close_history', 'dayend.month_close'],
    },
    tc: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: [
        'patient.chart',
        'patient.book',
        'patient.book_plan',
        'patient.emergency',
        'patient.next',
        'patient.schedule',
        'patient.register',
        'patient.insurance',
        'patient.verify_coverage',
        'patient.predetermination',
        'patient.predetermination_request',
        'patient.details',
        'patient.update',
        'patient.provider',
        'patient.follow_up_owner',
        'patient.recall_plan',
        'patient.referral',
        'patient.outreach',
        'patient.follow_up',
        'patient.ledger',
        'patient.membership',
        'patient.claims',
        'patient.estimate',
        'patient.communication',
        'patient.forms',
        'patient.clear',
      ],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.intake_requests', 'goto.attention', 'goto.unscheduled', 'goto.worklists', 'goto.office', 'goto.chart', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
    om: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: [
        'patient.book',
        'patient.book_plan',
        'patient.emergency',
        'patient.next',
        'patient.schedule',
        'patient.register',
        'patient.insurance',
        'patient.verify_coverage',
        'patient.details',
        'patient.update',
        'patient.provider',
        'patient.follow_up_owner',
        'patient.recall_plan',
        'patient.referral',
        'patient.outreach',
        'patient.follow_up',
        'patient.ledger',
        'patient.membership',
        'patient.claims',
        'patient.communication',
        'patient.forms',
        'patient.merge',
        'patient.clear',
      ],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.intake_requests', 'goto.attention', 'goto.unscheduled', 'goto.reviews', 'goto.record_bundle', 'goto.worklists', 'goto.office', 'goto.next_visit', 'goto.previous_visit'],
      dayend: ['dayend.sheet', 'dayend.deposit', 'dayend.close', 'dayend.reopen', 'dayend.close_history', 'dayend.month_close'],
    },
    acc: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.details', 'patient.ledger', 'patient.membership', 'patient.clear'],
      goto: [...GOTO_VIEW_ROWS],
      dayend: ['dayend.sheet', 'dayend.close_history', 'dayend.month_close'],
    },
    it: {
      root: ['patient', 'opening', 'goto', 'view', 'dayend', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.clear'],
      goto: [...GOTO_VIEW_ROWS],
      dayend: [],
    },
    agent_read_only: {
      root: ['find', 'patient', 'opening', 'goto', 'view', 'dayend', 'reports', 'setup', 'help', 'tasks', 'signout'],
      patient: ['patient.next', 'patient.schedule', 'patient.details', 'patient.clear'],
      goto: ['goto.schedule', 'goto.today', 'goto.next', 'goto.previous', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.attention', 'goto.worklists', 'goto.office', 'goto.next_visit', 'goto.previous_visit'],
      dayend: [],
    },
  };

  it('keeps the role template fixture and every declared registry permission aligned with src/permissions.rs', () => {
    const { allPermissions, templates } = parseRustPermissions();
    assert.deepEqual(ROLE_TEMPLATE_PERMISSIONS, templates);
    assert.deepEqual(Object.keys(EXPECTED_ENABLED).sort(), Object.keys(templates).sort());
    for (const [id, entry] of Object.entries(registry)) {
      const declared = [
        ...(entry.permission === undefined ? [] : [entry.permission]),
        ...(entry.alsoNeeds ?? []),
        ...(entry.needsAtOffice ?? []),
      ];
      for (const permission of declared) {
        assert.ok(allPermissions.has(permission), `${id} declares unknown permission ${permission}`);
      }
    }
    for (const permission of REPORT_PERMISSIONS) {
      assert.ok(allPermissions.has(permission), `REPORT_PERMISSIONS declares unknown permission ${permission}`);
    }
  });

  it('enables exactly the expected root, patient, goto and dayend rows for every role template', () => {
    const handlers = mergedHandlers();
    const enabledIds = (menuId: string, permissions: readonly string[]) => {
      const ctx: MenuContext = {
        permissions,
        officePermissions: permissions,
        screen: 'schedule',
        current: WITH_CURRENT,
        emergencyTypes: 1,
      };
      return rows(registry, menuId, ctx, handlers)
        .filter((row) => !row.dimmed && row.disabled !== true)
        .map((row) => row.id);
    };
    for (const [role, permissions] of Object.entries(ROLE_TEMPLATE_PERMISSIONS)) {
      const expected = EXPECTED_ENABLED[role];
      assert.ok(expected, `missing expected rows for ${role}`);
      for (const [menuId, key] of [
        ['', 'root'],
        ['patient', 'patient'],
        ['goto', 'goto'],
        ['dayend', 'dayend'],
      ] as const) {
        const ctx: MenuContext = {
          permissions,
          officePermissions: permissions,
          screen: 'schedule',
          current: WITH_CURRENT,
          emergencyTypes: 1,
        };
        const listed = rows(registry, menuId, ctx, handlers);
        for (const row of listed) {
          const entry = registry[row.id];
          const needed = [
            ...(entry.permission === undefined ? [] : [entry.permission]),
            ...(entry.alsoNeeds ?? []),
            ...(entry.needsAtOffice ?? []),
          ];
          const enabled = !row.dimmed && row.disabled !== true;
          if (row.id === 'reports') {
            assert.equal(enabled, REPORT_PERMISSIONS.some((p) => permissions.includes(p)), `${role} ${row.id}`);
          } else if (row.id === 'goto.worklists') {
            assert.equal(
              enabled,
              permissions.includes('claim.view') || permissions.includes('schedule.view'),
              `${role} ${row.id}`,
            );
          } else {
            assert.equal(enabled, needed.every((p) => permissions.includes(p)), `${role} ${row.id}`);
          }
        }
        assert.deepEqual(enabledIds(menuId, permissions), [...expected[key]], `${role} ${key}`);
      }
    }
  });
});

describe('every registry row that reads or posts declares a permission', () => {
  const SERVER_OPERATION_BY_ROW: Readonly<Record<string, string>> = {
    find: 'search_people',
    'patient.chart': 'chart_header',
    'patient.book': 'book_appointment',
    'patient.book_plan': 'book_appointment',
    'patient.emergency': 'book_appointment',
    'patient.next': 'day_book',
    'patient.schedule': 'day_book',
    'patient.register': 'register_patient',
    'patient.insurance': 'add_coverage',
    'patient.verify_coverage': 'record_verification',
    'patient.predetermination': 'record_predetermination',
    'patient.predetermination_request': 'request_predetermination',
    'patient.details': 'registration_view',
    'patient.update': 'set_person_details',
    'patient.provider': 'set_provider_of_record',
    'patient.follow_up_owner': 'set_treatment_follow_up_owner',
    'patient.recall_plan': 'set_recall_plan',
    'patient.referral': 'set_patient_referral',
    'patient.outreach': 'set_outreach_stop',
    'patient.follow_up': 'record_recall_contact',
    'patient.ledger': 'patient_ledger',
    'patient.membership': 'patient_membership',
    'patient.claims': 'patient_claims',
    'patient.estimate': 'patient_estimate',
    'patient.communication': 'set_communication_preference',
    'patient.forms': 'file_signed_form',
    'patient.merge': 'merge_patients',
    'goto.schedule': 'day_book',
    'goto.recall': 'due_recall',
    'goto.waitlist': 'list_waitlist',
    'goto.tasks': 'list_tasks',
    'goto.intake_requests': 'list_web_intake_requests',
    'goto.attention': 'day_book',
    'goto.unscheduled': 'cancelled_visits',
    'goto.reviews': 'pending_breakglass_reviews',
    'goto.record_bundle': 'pull_record_bundle',
    'goto.worklists': 'denials',
    'goto.import': 'import_remittance',
    'goto.chart': 'chart_header',
    'dayend.sheet': 'day_sheet',
    'dayend.deposit': 'post_deposit',
    'dayend.close': 'close_the_books',
    'dayend.reopen': 'reopen_period',
    'dayend.close_history': 'close_history',
    'dayend.month_close': 'month_close',
    reports: 'production',
    'appointment.confirm': 'confirm_appointment',
    'appointment.left_message': 'leave_message',
    'appointment.arrive': 'mark_arrived',
    'appointment.seat': 'seat_patient',
    'appointment.check_out': 'check_out',
    'appointment.reschedule': 'reschedule_appointment',
    'appointment.try_in': 'convert_lab_case_to_try_in',
    'appointment.lab_contact': 'record_lab_case_patient_contact',
    'appointment.provider_late': 'shift_provider_day',
    'appointment.book_next_recall': 'book_appointment',
    'appointment.good_faith_estimate': 'good_faith_estimate',
    'appointment.scan_card': 'scan_insurance_card',
    'appointment.deposit': 'collect_appointment_deposit',
    'appointment.no_show': 'mark_no_show',
    'appointment.cancel': 'cancel_appointment',
    'recall.book': 'book_appointment',
    'recall.outcome': 'record_recall_contact',
    'ledger.charge': 'post_charges',
    'ledger.payment': 'take_payment',
    'ledger.payment_plan': 'set_up_payment_plan',
    'ledger.end_payment_plan': 'end_payment_plan',
    'ledger.refund': 'refund_receipt',
    'ledger.unapply': 'unapply_allocation',
    'ledger.apply_credit': 'apply_credit',
    'ledger.waive_fee': 'waive_late_cancel_fee',
    'ledger.reverse': 'reverse_entry',
    'gfe.give': 'give_good_faith_estimate',
    'claims.new': 'create_claim',
    'claims.attach': 'attach_claim_documents',
    'claims.submit': 'submit_claim_paper',
    'claims.eob': 'post_eob',
    'claims.recoup': 'post_recoupment',
    'claims.unpost': 'unpost_carrier_payment',
    'claims.close': 'close_claim',
    'claims.refuse': 'reject_claim',
    'claims.discard': 'discard_claim',
    'claims.amend': 'replace_claim',
    'claims.fix': 'revise_procedure',
    'estimate.correct_max': 'correct_annual_max_accumulator',
    'reviews.review': 'review_breakglass',
    'reviews.flag': 'review_breakglass',
    'reviews.undo': 'undo_breakglass_review',
    'setup.close_day': 'close_office_day',
    'setup.users': 'list_users',
    'setup.sessions': 'list_active_sessions',
    'setup.fees': 'set_fee',
    'setup.dhmo_plan': 'create_dhmo_plan',
    'setup.provider_network': 'set_provider_plan_network',
    'setup.idle_lock': 'set_idle_lock_minutes',
    'setup.referral_sources': 'set_referral_source',
    'setup.labs': 'set_lab',
    'setup.referral_providers': 'set_referral_provider',
    'setup.policies': 'set_practice_policies',
    'setup.export': 'practice_export',
    'setup.online_booking': 'set_online_booking_rule',
    'setup.api_clients': 'list_api_clients',
    'setup.integrations': 'list_integrations',
    'view.staging_evidence': 'staging_evidence',
    'view.srp_recommendations': 'current_perio_exam',
    'view.compare': 'compare_perio_exam',
    'view.compare_graph': 'compare_perio_exam',
    'view.export_perio': 'export_perio_exam',
    'view.print_exam': 'current_perio_exam',
    'view.exam_versions': 'perio_exam_versions',
    'view.tooth': 'chart_documents',
    'tasks.open': 'list_tasks',
    'tasks.new': 'create_staff_task',
    'tasks.complete': 'complete_staff_task',
    'tasks.reassign': 'assign_staff_task',
    'tasks.snooze': 'snooze_staff_task',
    'tasks.reopen': 'reopen_staff_task',
    'tasks.cancel': 'cancel_staff_task',
  };

  const CLIENT_OR_SCOPED_ROWS: Readonly<Record<string, string>> = {
    'patient.clear': 'client',
    'opening.30': 'schedule_view',
    'opening.60': 'schedule_view',
    'opening.90': 'schedule_view',
    'opening.clear': 'schedule_view',
    'goto.today': 'schedule_view',
    'goto.next': 'schedule_view',
    'goto.previous': 'schedule_view',
    'goto.attention_clear': 'schedule_view',
    'goto.office': 'schedule_view',
    'goto.open_day': 'schedule_view',
    'goto.next_visit': 'schedule_view',
    'goto.previous_visit': 'schedule_view',
    'view.operatory': 'schedule_view',
    'view.provider': 'schedule_view',
    'view.week': 'schedule_view',
    'view.density': 'schedule_view',
    'view.privacy': 'schedule_or_home_patient',
    'dayend.print': 'card_open',
    'dayend.day': 'card_open',
    'report.period': 'card_open',
    'report.filter': 'card_open',
    'report.drill': 'card_open',
    'report.back': 'card_open',
    'report.open': 'card_open',
    'report.print': 'card_open',
    'report.export': 'card_open',
    'estimate.print': 'card_open',
    'gfe.print': 'card_open',
    'ledger.statement': 'card_open',
    'ledger.family_statement': 'card_open',
    help: 'client',
    'recall.due': 'card_open',
    'recall.unbooked': 'card_open',
    'recall.back': 'card_open',
    undo: 'undo',
    signout: 'auth',
    'setup.second_factor': 'auth',
    'setup.quick_buttons': 'client',
    'setup.learn': 'client',
    'view.primary': 'chart_open',
    'view.exam': 'chart_open',
    'view.entry_date': 'chart_open',
    'view.skip_implants': 'chart_open',
    'view.alternate_recession': 'chart_open',
    'record.unsaved.send': 'chart_open',
    'record.unsaved.discard': 'chart_open',
    'record.unsaved.sign_in': 'chart_open',
  };

  it('classifies every leaf row of the merged registry and requires a permission gate on every server flow', () => {
    const { operations } = parseRustPermissions();
    const recordLeaves = Object.entries(registry)
      .filter(([id, entry]) => id.startsWith(`${RECORD}.`) && entry.run !== undefined && !(id in CLIENT_OR_SCOPED_ROWS))
      .map(([id]) => id);
    const allLeaves = Object.entries(registry)
      .filter(([, entry]) => entry.run !== undefined || entry.provider !== undefined)
      .map(([id]) => id)
      .sort();
    const classified = [
      ...Object.keys(SERVER_OPERATION_BY_ROW),
      ...Object.keys(CLIENT_OR_SCOPED_ROWS),
      ...recordLeaves,
    ].sort();
    assert.deepEqual(classified, allLeaves);
    for (const id of Object.keys(SERVER_OPERATION_BY_ROW)) {
      assert.equal(id in CLIENT_OR_SCOPED_ROWS, false, `${id} listed twice`);
      const operation = SERVER_OPERATION_BY_ROW[id];
      assert.ok(operations.has(operation), `${id} references unknown server operation ${operation}`);
      const entry = registry[id];
      const hasDirect =
        entry.permission !== undefined ||
        (entry.alsoNeeds?.length ?? 0) > 0 ||
        (entry.needsAtOffice?.length ?? 0) > 0;
      const hasAlternativeGuard =
        (id === 'reports' && entry.disabled === 'reports:none') ||
        (id === 'goto.worklists' && entry.disabled === 'worklists:none') ||
        (id === 'claims.refuse' && entry.alsoDisabled === 'claim:refuse:unpermitted');
      assert.ok(hasDirect || hasAlternativeGuard, `${id} calls ${operation} without declaring a permission`);
    }
    for (const id of recordLeaves) {
      const entry = registry[id];
      const hasDirect =
        entry.permission !== undefined ||
        (entry.alsoNeeds?.length ?? 0) > 0 ||
        (entry.needsAtOffice?.length ?? 0) > 0;
      assert.ok(hasDirect, `${id} under record lacks a permission`);
    }
  });
});

describe('payer refused row', () => {
  const refuseRow = (permissions: string[], officePermissions: string[], claimActions: string[]) =>
    rows(registry, 'claims', { permissions, officePermissions, screen: 'schedule', claimsOpen: true, claimActions }, dayBookHandlers()).find(
      (row) => row.id === 'claims.refuse',
    );
  const PREPARE = 'claim.prepare';
  const ADJUDICATE = 'claim.adjudicate';

  it('is offered to a user holding claim.prepare when a rejection is allowed, whatever office they work at', () => {
    assert.equal(refuseRow([PREPARE], [], ['reject'])?.dimmed, false);
    assert.equal(refuseRow([PREPARE], [], ['reject'])?.disabled, undefined);
  });

  it('is offered to a user holding claim.adjudicate at the office when a denial is allowed', () => {
    assert.equal(refuseRow([ADJUDICATE], [ADJUDICATE], ['deny'])?.disabled, undefined);
  });

  it('is dimmed naming both permissions when the user holds the permission of no allowed option', () => {
    const reason = 'Needs claim.prepare to reject or claim.adjudicate to deny';
    for (const [held, atOffice, actions] of [
      [[], [], ['reject', 'deny']],
      [[ADJUDICATE], [ADJUDICATE], ['reject']],
      [[PREPARE], [], ['deny']],
      [[ADJUDICATE], [], ['deny']],
    ] as const) {
      const row = refuseRow([...held], [...atOffice], [...actions]);
      assert.deepEqual([row?.disabled, row?.reason], [true, reason], JSON.stringify([held, atOffice, actions]));
    }
  });

  it('is dimmed as not allowed for this claim when neither action is allowed, even for a user who holds both', () => {
    const row = refuseRow([PREPARE, ADJUDICATE], [ADJUDICATE], ['submit', 'close']);
    assert.deepEqual([row?.disabled, row?.reason], [true, 'Not allowed for this claim now']);
  });
});

describe('needs attention and unscheduled rows', () => {
  const ctx: MenuContext = { permissions: ['schedule.view', 'schedule.book'], screen: 'schedule' };
  const goto = (context: MenuContext) =>
    rows(registry, 'goto', context, dayBookHandlers()).map((row) => row.id);

  it('shows the remove-filter row only while an attention filter is set', () => {
    assert.equal(goto(ctx).includes('goto.attention_clear'), false);
    assert.equal(goto({ ...ctx, attention: 'unconfirmed' }).includes('goto.attention_clear'), true);
  });

  it('runs the attention, clear and unscheduled handlers from their rows', () => {
    const handlers = dayBookHandlers();
    const set = { ...ctx, attention: 'time_review' };
    assert.deepEqual(summon(registry, 'goto.attention', ctx, handlers), { type: 'run', name: 'goto_attention' });
    assert.deepEqual(summon(registry, 'goto.attention_clear', set, handlers), { type: 'run', name: 'attention_clear' });
    assert.deepEqual(summon(registry, 'goto.unscheduled', ctx, handlers), { type: 'run', name: 'goto_unscheduled' });
  });

  it('names the permission missing for the unscheduled row, read or post', () => {
    const handlers = dayBookHandlers();
    assert.deepEqual(summon(registry, 'goto.unscheduled', { ...ctx, permissions: ['schedule.book'] }, handlers), {
      type: 'denied',
      permission: 'schedule.view',
    });
    assert.deepEqual(
      summon(registry, 'goto.unscheduled', { ...ctx, officePermissions: ['schedule.view'] }, handlers),
      { type: 'denied', permission: 'schedule.book' },
    );
  });

  it('is unavailable off the schedule screen', () => {
    assert.deepEqual(summon(registry, 'goto.attention', { ...ctx, screen: 'chart' }, mergedHandlers()), {
      type: 'unavailable',
    });
    assert.deepEqual(summon(registry, 'goto.unscheduled', { ...ctx, screen: 'chart' }, mergedHandlers()), {
      type: 'unavailable',
    });
  });
});

describe('patient menu arrival highlight and clear position', () => {
  const WITH_NEXT_VISIT: MenuContext['current'] = {
    patientId: 'p',
    chartId: 'c',
    name: 'Owen Mbeki',
    chartNumber: '1004',
    nextVisit: { appointmentId: 'a', officeId: 'o', date: '2026-11-22' },
  };
  const WITHOUT_NEXT_VISIT: MenuContext['current'] = {
    patientId: 'p',
    chartId: 'c',
    name: 'Owen Mbeki',
    chartNumber: '1004',
    nextVisit: null,
  };

  function openPatientMenu(ctx: MenuContext, handlers: Handlers): MenuOverlay {
    const opened = pressMenu(openRoot(), 'p', registry, ctx, handlers);
    if (opened === null || opened.overlay.type !== 'menu') throw new Error('expected patient menu to open');
    return opened.overlay;
  }

  function highlightedId(overlay: MenuOverlay, ctx: MenuContext, handlers: Handlers): string | undefined {
    return menuScreen(registry, overlay, ctx, handlers, scheduleRootTitle).rows.find((row) => row.highlighted)?.id;
  }

  it('places patient.clear as the last row of the Patient menu', () => {
    const patientKeys = Object.keys(scheduleRegistry).filter((id) => id.startsWith('patient.'));
    assert.equal(patientKeys[patientKeys.length - 1], 'patient.clear');
    const handlers = mergedHandlers();
    const listed = rows(
      registry,
      'patient',
      { permissions: ROLE_TEMPLATE_PERMISSIONS.dds, officePermissions: ROLE_TEMPLATE_PERMISSIONS.dds, screen: 'schedule', current: WITH_NEXT_VISIT, emergencyTypes: 1 },
      handlers,
    );
    assert.equal(listed[listed.length - 1]?.id, 'patient.clear');
    assert.equal(listed[listed.length - 1]?.key, 'x');
  });

  it('highlights patient.chart on arrival in the Patient menu for Owner with a current patient', () => {
    const handlers = mergedHandlers();
    const ctx: MenuContext = {
      permissions: ROLE_TEMPLATE_PERMISSIONS.own,
      officePermissions: ROLE_TEMPLATE_PERMISSIONS.own,
      screen: 'home',
      current: WITHOUT_NEXT_VISIT,
    };
    const overlay = openPatientMenu(ctx, handlers);
    assert.equal(highlightedId(overlay, ctx, handlers), 'patient.chart');
    assert.deepEqual(pressMenu(overlay, 'Enter', registry, ctx, handlers), {
      overlay: { type: 'closed' },
      run: 'open_patient_chart',
      route: 'patient.chart',
    });
  });

  it('highlights patient.details on arrival in the Patient menu for Outside accountant with a current patient', () => {
    const handlers = mergedHandlers();
    const ctx: MenuContext = {
      permissions: ROLE_TEMPLATE_PERMISSIONS.acc,
      officePermissions: ROLE_TEMPLATE_PERMISSIONS.acc,
      screen: 'home',
      current: WITHOUT_NEXT_VISIT,
    };
    const overlay = openPatientMenu(ctx, handlers);
    assert.equal(highlightedId(overlay, ctx, handlers), 'patient.details');
    assert.deepEqual(pressMenu(overlay, 'Enter', registry, ctx, handlers), {
      overlay: { type: 'closed' },
      run: 'show_patient_card',
      route: 'patient.details',
    });
  });

  it('highlights the expected arrival row in the Patient menu for every other role template', () => {
    const handlers = mergedHandlers();
    const cases: Array<[string, MenuContext['current'], string]> = [
      ['dds', WITH_NEXT_VISIT, 'patient.chart'],
      ['hyg', WITH_NEXT_VISIT, 'patient.chart'],
      ['ef', WITH_NEXT_VISIT, 'patient.chart'],
      ['ast', WITH_NEXT_VISIT, 'patient.chart'],
      ['tc', WITH_NEXT_VISIT, 'patient.chart'],
      ['fd', WITH_NEXT_VISIT, 'patient.book'],
      ['om', WITH_NEXT_VISIT, 'patient.book'],
      ['bil', WITH_NEXT_VISIT, 'patient.next'],
      ['bil', WITHOUT_NEXT_VISIT, 'patient.schedule'],
    ];
    for (const [role, current, expected] of cases) {
      const permissions = ROLE_TEMPLATE_PERMISSIONS[role];
      const ctx: MenuContext = {
        permissions,
        officePermissions: permissions,
        screen: 'schedule',
        current,
        emergencyTypes: 1,
      };
      const overlay = openPatientMenu(ctx, handlers);
      assert.equal(highlightedId(overlay, ctx, handlers), expected, `${role} nextVisit=${Boolean(current?.nextVisit)}`);
    }
  });
});
