import assert from 'node:assert/strict';
import { describe, it, mock } from 'node:test';
import { NO_REVIEWS } from './breakglass.ts';
import type { ReviewCounts } from './breakglass.ts';
import { RECORD } from './chart.ts';
import { installDomStubs } from './domStubs.ts';
import { MenuCancel } from './controller.ts';
import { menuScreen } from './model.ts';
import type { CurrentPatient, MenuContext, Overlay } from './model.ts';
import { registry } from './registry.ts';
import { createMenuShell } from './shell.ts';
import type { MenuContribution } from './shell.ts';

installDomStubs();

type Harness = {
  shell: ReturnType<typeof createMenuShell>;
  overlay: () => Overlay;
  ran: Array<{ name: string; ctx: MenuContext }>;
  signedOut: () => number;
  registered: () => number;
  shellRan: string[];
  current: () => CurrentPatient | null;
  privacy: () => boolean;
  setOfficeId: (id: string | null) => void;
  setLedgerOpen: (open: boolean) => void;
  setLedgerRowActions: (actions: readonly string[]) => void;
  setDaySheetOpen: (open: boolean) => void;
  setReportOpen: (open: boolean) => void;
  setReportRow: (actions: readonly string[], drilled?: boolean, filterable?: boolean) => void;
  setEmergencyTypes: (count: number | null) => void;
  setClaims: (open: boolean, actions?: readonly string[], fixable?: boolean) => void;
  setReviews: (open: boolean, actions?: readonly string[], undoable?: boolean, counts?: ReviewCounts) => void;
  setEstimateOpen: (open: boolean) => void;
};

const NO_ONE: CurrentPatient = {
  patientId: 'patient-9',
  chartId: 'chart-9',
  name: 'Wren Ashdown',
  chartNumber: '1009',
  nextVisit: null,
};

function harness(
  ctx: MenuContext,
  names: readonly string[],
  over: Partial<MenuContribution> = {},
  found: CurrentPatient | null = null,
  start: CurrentPatient | null = null,
): Harness {
  let overlay: Overlay = { type: 'closed' };
  let current = start;
  let officeId: string | null = null;
  let privacy = false;
  let ledgerOpen = false;
  let ledgerRowActions: readonly string[] = [];
  let daySheetOpen = false;
  let reportOpen = false;
  let reportRowActions: readonly string[] = [];
  let reportDrilled = false;
  let reportFilterable = false;
  let claimsOpen = false;
  let claimActions: readonly string[] = [];
  let claimFixable = false;
  let claimRecoupable = false;
  let reviewsOpen = false;
  let reviewActions: readonly string[] = [];
  let reviewUndoable = false;
  let reviewCounts: ReviewCounts = NO_REVIEWS;
  let estimateOpen = false;
  let emergencyTypes: number | null = null;
  let signedOut = 0;
  let registered = 0;
  const shellRan: string[] = [];
  const ran: Harness['ran'] = [];
  const run: MenuContribution['run'] = Object.fromEntries(
    names.map((name) => [name, { fn: (given: MenuContext) => ran.push({ name, ctx: given }), posts: true }]),
  );
  const contribution: MenuContribution = { run, ctx: () => ctx, ...over };
  const shell = createMenuShell({
    read: () => overlay,
    write: (next) => {
      overlay = next;
    },
    contribution: () => contribution,
    people: { provider: () => [], found: () => found },
    signOut: () => {
      signedOut += 1;
    },
    officeId: () => officeId,
    current: () => current,
    setCurrent: (next) => {
      current = next;
    },
    privacy: () => privacy,
    togglePrivacy: () => {
      privacy = !privacy;
    },
    registerPatient: () => {
      registered += 1;
    },
    addInsurance: () => {
      shellRan.push('add_insurance');
    },
    verifyCoverage: () => {
      shellRan.push('verify_coverage');
    },
    recordPredetermination: () => {
      shellRan.push('record_predetermination');
    },
    requestPredetermination: () => {
      shellRan.push('request_predetermination');
    },
    bookEmergencyVisit: () => {
      shellRan.push('emergency_visit');
    },
    emergencyTypes: () => emergencyTypes,
    showPatientCard: () => {
      shellRan.push('show_patient_card');
    },
    updatePersonDetails: () => {
      shellRan.push('update_person_details');
    },
    setProviderOfRecord: () => {
      shellRan.push('set_provider_of_record');
    },
    setTreatmentFollowUpOwner: () => {
      shellRan.push('set_treatment_follow_up_owner');
    },
    setRecallPlan: () => {
      shellRan.push('set_recall_plan');
    },
    setPatientReferral: () => {
      shellRan.push('set_patient_referral');
    },
    setOutreachStop: () => {
      shellRan.push('set_outreach_stop');
    },
    manageCommunication: () => {
      shellRan.push('manage_communication');
    },
    recordFollowUpCall: () => {
      shellRan.push('record_follow_up_call');
    },
    mergePatient: () => {
      shellRan.push('merge_patient');
    },
    ledgerOpen: () => ledgerOpen,
    ledgerRowActions: () => ledgerRowActions,
    ledgerPlanActions: () => null,
    ledgerApplicableCredit: () => null,
    showLedger: () => {
      shellRan.push('show_ledger');
    },
    manageMembership: () => {
      shellRan.push('manage_membership');
    },
    postLedgerCharges: () => {
      shellRan.push('ledger_charge');
    },
    takeLedgerPayment: () => {
      shellRan.push('ledger_payment');
    },
    setUpLedgerPaymentPlan: () => {
      shellRan.push('ledger_payment_plan');
    },
    endLedgerPaymentPlan: () => {
      shellRan.push('ledger_end_payment_plan');
    },
    refundLedger: () => {
      shellRan.push('ledger_refund');
    },
    unapplyLedger: () => {
      shellRan.push('ledger_unapply');
    },
    applyLedgerCredit: () => {
      shellRan.push('ledger_apply_credit');
    },
    waiveLedgerFee: () => {
      shellRan.push('ledger_waive_fee');
    },
    reverseLedgerRow: () => {
      shellRan.push('ledger_reverse');
    },
    printStatement: () => {
      shellRan.push('ledger_statement');
    },
    printFamilyStatement: () => {
      shellRan.push('ledger_family_statement');
    },
    daySheetOpen: () => daySheetOpen,
    showDaySheet: () => {
      shellRan.push('show_day_sheet');
    },
    printDaySheet: () => {
      shellRan.push('print_day_sheet');
    },
    chooseDaySheetDay: () => {
      shellRan.push('choose_day_sheet_day');
    },
    reportOpen: () => reportOpen,
    reportRowActions: () => reportRowActions,
    reportDrilled: () => reportDrilled,
    reportFilterable: () => reportFilterable,
    showReports: () => {
      shellRan.push('show_reports');
    },
    showWorklists: () => {
      shellRan.push('show_worklists');
    },
    chooseReportPeriod: () => {
      shellRan.push('choose_report_period');
    },
    chooseReportFilter: () => {
      shellRan.push('choose_report_filter');
    },
    drillReportRow: () => {
      shellRan.push('drill_report_row');
    },
    reportBack: () => {
      shellRan.push('report_back');
    },
    openReportPatient: () => {
      shellRan.push('open_report_patient');
    },
    printReport: () => {
      shellRan.push('print_report');
    },
    exportReport: () => {
      shellRan.push('report_export');
    },
    depositFunds: () => {
      shellRan.push('deposit_funds');
    },
    closeBooks: () => {
      shellRan.push('close_books');
    },
    reopenBooks: () => {
      shellRan.push('reopen_books');
    },
    showCloseHistory: () => {
      shellRan.push('show_close_history');
    },
    showMonthClose: () => {
      shellRan.push('show_month_close');
    },
    importRemittance: () => {
      shellRan.push('import_remittance');
    },
    claimsOpen: () => claimsOpen,
    claimActions: () => claimActions,
    claimFixable: () => claimFixable,
    claimRecoupable: () => claimRecoupable,
    showClaims: () => {
      shellRan.push('show_claims');
    },
    newClaim: () => {
      shellRan.push('claims_new');
    },
    attachClaim: () => {
      shellRan.push('claims_attach');
    },
    submitClaim: () => {
      shellRan.push('claims_submit');
    },
    postClaimEob: () => {
      shellRan.push('claims_eob');
    },
    recoupClaim: () => {
      shellRan.push('claims_recoup');
    },
    unpostClaim: () => {
      shellRan.push('claims_unpost');
    },
    closeClaim: () => {
      shellRan.push('claims_close');
    },
    refuseClaim: () => {
      shellRan.push('claims_refuse');
    },
    discardClaim: () => {
      shellRan.push('claims_discard');
    },
    replaceClaim: () => {
      shellRan.push('claims_replace');
    },
    fixClaim: () => {
      shellRan.push('claims_fix');
    },
    reviewsOpen: () => reviewsOpen,
    reviewActions: () => reviewActions,
    reviewUndoable: () => reviewUndoable,
    reviewCounts: () => reviewCounts,
    showReviews: () => {
      shellRan.push('show_break_glass_reviews');
    },
    reviewUse: () => {
      shellRan.push('reviews_review');
    },
    flagUse: () => {
      shellRan.push('reviews_flag');
    },
    undoReview: () => {
      shellRan.push('reviews_undo');
    },
    showUsers: () => {
      shellRan.push('show_users');
    },
    showSessions: () => {
      shellRan.push('show_sessions');
    },
    setUpSecondFactor: () => {
      shellRan.push('set_up_second_factor');
    },
    setFee: () => {
      shellRan.push('set_fee');
    },
    setProviderNetwork: () => {
      shellRan.push('set_provider_network');
    },
    setIdleLock: () => {
      shellRan.push('set_idle_lock');
    },
    showReferralSources: () => {
      shellRan.push('show_referral_sources');
    },
    showLabs: () => {
      shellRan.push('show_labs');
    },
    setPracticePolicies: () => {
      shellRan.push('set_practice_policies');
    },
    exportPractice: () => {
      shellRan.push('export_practice');
    },
    setOnlineBookingRule: () => {
      shellRan.push('set_online_booking_rule');
    },
    showApiClients: () => {
      shellRan.push('show_api_clients');
    },
    showIntegrations: () => {
      shellRan.push('show_integrations');
    },
    showWaitlist: () => {
      shellRan.push('show_waitlist');
    },
    showRecordBundle: () => {
      shellRan.push('show_record_bundle');
    },
    showIntakeRequests: () => {
      shellRan.push('show_intake_requests');
    },
    estimateOpen: () => estimateOpen,
    showEstimate: () => {
      shellRan.push('show_estimate');
    },
    printEstimate: () => {
      shellRan.push('print_estimate');
    },
    correctAnnualMax: () => {
      shellRan.push('correct_annual_max');
    },
    goodFaithOpen: () => false,
    goodFaithActions: () => [],
    goodFaithGiven: () => false,
    giveGoodFaith: () => {
      shellRan.push('give_good_faith_estimate');
    },
    printGoodFaith: () => {
      shellRan.push('print_good_faith_estimate');
    },
  });
  return {
    shell,
    setOfficeId: (id) => {
      officeId = id;
    },
    setLedgerOpen: (open) => {
      ledgerOpen = open;
    },
    setLedgerRowActions: (actions) => {
      ledgerRowActions = actions;
    },
    setDaySheetOpen: (open) => {
      daySheetOpen = open;
    },
    setReportOpen: (open) => {
      reportOpen = open;
    },
    setReportRow: (actions, drilled = false, filterable = false) => {
      reportRowActions = actions;
      reportDrilled = drilled;
      reportFilterable = filterable;
    },
    setEmergencyTypes: (count) => {
      emergencyTypes = count;
    },
    setClaims: (open, actions = [], fixable = false, recoupable = false) => {
      claimsOpen = open;
      claimActions = actions;
      claimFixable = fixable;
      claimRecoupable = recoupable;
    },
    setReviews: (open, actions = [], undoable = false, counts = NO_REVIEWS) => {
      reviewsOpen = open;
      reviewActions = actions;
      reviewUndoable = undoable;
      reviewCounts = counts;
    },
    setEstimateOpen: (open) => {
      estimateOpen = open;
    },
    overlay: () => overlay,
    ran,
    signedOut: () => signedOut,
    registered: () => registered,
    shellRan,
    current: () => current,
    privacy: () => privacy,
  };
}

function topFrame(overlay: Overlay) {
  if (overlay.type !== 'menu') throw new Error('expected a menu');
  return overlay.stack[overlay.stack.length - 1];
}

function stackIds(overlay: Overlay): string[] {
  if (overlay.type !== 'menu') throw new Error('expected a menu');
  return overlay.stack.map((frame) => frame.menuId);
}

describe('menu shell', () => {
  it('runs the schedule screen handler with the screen context through the shell menu keys', () => {
    const { shell, ran } = harness(
      { permissions: ['schedule.flow'], screen: 'schedule', selection: 'visit-1', allowedActions: ['arrive'] },
      ['mark_arrived'],
    );
    shell.open();
    shell.press('a');
    shell.press('r');
    assert.equal(ran.length, 1);
    assert.equal(ran[0]?.name, 'mark_arrived');
    assert.equal(ran[0]?.ctx.selection, 'visit-1');
    assert.deepEqual(ran[0]?.ctx.allowedActions, ['arrive']);
  });

  it('hides the appointment rows when the screen reports no selection', () => {
    const { shell, overlay, ran } = harness({ permissions: ['schedule.flow'], screen: 'schedule' }, ['mark_arrived']);
    shell.open();
    shell.press('a');
    assert.equal(topFrame(overlay()).menuId, '');
    assert.equal(topFrame(overlay()).filter, 'a');
    assert.deepEqual(ran, []);
  });

  it('opens the chart rows under record from the root and runs the chart handler with the route and selected teeth', () => {
    const { shell, ran } = harness({ permissions: ['chart.record'], screen: 'chart', teeth: [14] }, ['record_chart']);
    shell.open();
    shell.press('r');
    shell.press('p');
    shell.press('c');
    shell.press('g');
    assert.equal(ran.length, 1);
    assert.equal(ran[0]?.name, 'record_chart');
    assert.equal(ran[0]?.ctx.route, 'record.plan.crown.gold');
    assert.deepEqual(ran[0]?.ctx.teeth, [14]);
  });

  it('keeps the chart rows off the schedule root', () => {
    const { shell, overlay } = harness({ permissions: ['chart.record'], screen: 'schedule' }, ['record_chart']);
    shell.open();
    shell.press('r');
    assert.equal(topFrame(overlay()).menuId, '');
    assert.equal(topFrame(overlay()).filter, 'r');
  });

  it('opens the keybinding list from the question mark without a screen handler for it', () => {
    const { shell, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.open();
    shell.press('?');
    assert.deepEqual(overlay(), { type: 'keys', filter: '' });
  });

  it('summons a route and runs its handler with the screen context', () => {
    const { shell, ran } = harness({ permissions: [], screen: 'schedule', today: '2026-11-10' }, ['goto_today']);
    shell.summon('goto.today');
    assert.equal(ran[0]?.name, 'goto_today');
    assert.equal(ran[0]?.ctx.today, '2026-11-10');
  });

  it('cancels a pending prompt when the menu closes', async () => {
    const { shell, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
    const pending = shell.select([{ id: 'a', label: 'A' }]);
    const cancelled = assert.rejects(pending, MenuCancel);
    shell.close();
    await cancelled;
    assert.equal(overlay().type, 'closed');
  });

  it('cancels a pending prompt when the menu is opened at the root again', async () => {
    const { shell, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
    const pending = shell.select([{ id: 'a', label: 'A' }]);
    const cancelled = assert.rejects(pending, MenuCancel);
    shell.open();
    await cancelled;
    assert.deepEqual(stackIds(overlay()), ['']);
  });

  it('toggles the menu open and closed', () => {
    const { shell, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.toggle();
    assert.equal(shell.isOpen(), true);
    shell.toggle();
    assert.equal(overlay().type, 'closed');
    assert.equal(shell.isOpen(), false);
  });
});

describe('menu entry point', () => {
  const chart: MenuContext = { permissions: ['chart.record'], screen: 'chart' };

  it('closes at record when the menu was opened there and goes back a level first', () => {
    const { shell, overlay } = harness(chart, ['record_chart']);
    shell.toggle(RECORD);
    shell.press('p');
    const opened = overlay();
    assert.deepEqual(stackIds(opened), [RECORD, 'record.plan']);
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    assert.deepEqual(
      screen.crumbs.map((crumb) => crumb.label),
      ['Record', 'Plan'],
    );
    shell.press('Escape');
    assert.deepEqual(stackIds(overlay()), [RECORD]);
    shell.press('Escape');
    assert.equal(overlay().type, 'closed');
  });

  it('goes back level by level from a root opened menu and closes only at the root', () => {
    const { shell, overlay } = harness(chart, ['record_chart']);
    shell.open();
    shell.press('r');
    shell.press('p');
    assert.deepEqual(stackIds(overlay()), ['', RECORD, 'record.plan']);
    shell.press('Escape');
    assert.deepEqual(stackIds(overlay()), ['', RECORD]);
    shell.press('Escape');
    assert.deepEqual(stackIds(overlay()), ['']);
    shell.press('Escape');
    assert.equal(overlay().type, 'closed');
  });

  it('starts a summoned submenu at the given entry and closes there', () => {
    const { shell, overlay } = harness(chart, ['record_chart']);
    shell.summon('record.plan', RECORD);
    assert.deepEqual(stackIds(overlay()), [RECORD, 'record.plan']);
    shell.press('Backspace');
    assert.deepEqual(stackIds(overlay()), [RECORD]);
    shell.press('Backspace');
    assert.equal(overlay().type, 'closed');
  });

  it('starts a summoned submenu at the root when no entry is given', () => {
    const { shell, overlay } = harness(chart, ['record_chart']);
    shell.summon('record.plan');
    assert.deepEqual(stackIds(overlay()), ['', RECORD, 'record.plan']);
  });

  it('does nothing when a summoned route sits under a parent whose guard fails on this screen', () => {
    const { shell, overlay, ran } = harness({ permissions: ['chart.record'], screen: 'schedule' }, ['record_chart']);
    shell.summon('record.plan');
    shell.summon('record.plan.crown.gold');
    assert.equal(overlay().type, 'closed');
    assert.deepEqual(ran, []);
  });
});

describe('menu keys on every screen', () => {
  it('asks to confirm sign out and signs out on enter', () => {
    const { shell, overlay, signedOut } = harness({ permissions: [], screen: 'chart' }, []);
    shell.open();
    shell.press('q');
    assert.equal(signedOut(), 0);
    if (overlay().type !== 'menu') throw new Error('expected a menu');
    assert.equal((overlay() as { confirmId: string | null }).confirmId, 'signout');
    shell.press('Enter');
    assert.equal(signedOut(), 1);
    assert.equal(overlay().type, 'closed');
  });

  it('runs the highlighted keybinding on enter and moves the highlight with the arrow keys', () => {
    const { shell, overlay, ran } = harness({ permissions: [], screen: 'schedule', today: '2026-11-10' }, ['goto_today']);
    shell.open();
    shell.press('?');
    const items = shell.keyItems('');
    const target = items.findIndex((item) => item.id === 'goto.today');
    assert.ok(target > 0);
    for (let step = 0; step < target; step += 1) shell.pressKeys('ArrowDown');
    assert.equal(shell.pressKeys('Enter'), true);
    assert.equal(ran[0]?.name, 'goto_today');
    assert.equal(overlay().type, 'closed');
  });

  it('leaves the keybinding list open when enter finds no row', () => {
    const { shell, overlay, ran } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.open();
    shell.press('?');
    for (const key of 'zzzz') shell.pressKeys(key);
    assert.equal(shell.pressKeys('Enter'), true);
    assert.equal(overlay().type, 'keys');
    assert.deepEqual(ran, []);
  });

  it('names the root after the screen', () => {
    assert.equal(harness({ permissions: [], screen: 'chart' }, []).shell.rootTitle(), 'Chart');
    assert.equal(harness({ permissions: [], screen: 'perio' }, []).shell.rootTitle(), 'Chart');
    assert.equal(harness({ permissions: [], screen: 'schedule' }, []).shell.rootTitle(), 'Schedule');
  });
});

describe('find patient on every screen', () => {
  it('makes the chosen patient current and opens the patient menu on the schedule', () => {
    const { shell, overlay, current } = harness({ permissions: ['patient.view'], screen: 'schedule' }, [], {}, NO_ONE);
    shell.summon('find');
    shell.choose('find.patient-9');
    assert.deepEqual(current(), NO_ONE);
    assert.equal(topFrame(overlay()).menuId, 'patient');
  });

  it('makes the chosen patient current and opens the patient menu on the chart', () => {
    const { shell, overlay, current, ran } = harness({ permissions: ['patient.view'], screen: 'chart' }, [], {}, NO_ONE);
    shell.summon('find');
    shell.choose('find.patient-9');
    assert.deepEqual(current(), NO_ONE);
    assert.equal(topFrame(overlay()).menuId, 'patient');
    assert.deepEqual(ran, []);
  });

  it('names the patient in the menu crumb', () => {
    const { shell, overlay } = harness({ permissions: ['patient.view'], screen: 'schedule' }, [], {}, NO_ONE);
    shell.summon('find');
    shell.choose('find.patient-9');
    assert.equal(topFrame(overlay()).prompt, 'Wren Ashdown');
  });

  it('masks the patient in the menu crumb in privacy mode', () => {
    const { shell, overlay } = harness({ permissions: ['patient.view'], screen: 'schedule' }, [], {}, NO_ONE);
    shell.open();
    shell.press('v');
    shell.press('h');
    shell.summon('find');
    shell.choose('find.patient-9');
    assert.equal(topFrame(overlay()).prompt, 'W. Ashdown');
  });

  it('keeps the current patient when the menu closes', () => {
    const { shell, current } = harness({ permissions: ['patient.view'], screen: 'schedule' }, [], {}, NO_ONE);
    shell.summon('find');
    shell.choose('find.patient-9');
    shell.close();
    assert.deepEqual(current(), NO_ONE);
  });

  it('refuses to summon find without patient.view and opens no provider', () => {
    const { shell, overlay, current } = harness({ permissions: [], screen: 'schedule' }, [], {}, NO_ONE);
    shell.summon('find');
    const refused = overlay();
    if (refused.type !== 'menu') throw new Error('expected a menu');
    assert.equal(refused.denied, 'patient.view');
    assert.deepEqual(stackIds(refused), ['']);
    const screen = menuScreen(registry, refused, shell.ctx(), shell.handlers(), shell.rootTitle());
    assert.equal(screen.denied, 'Needs patient.view. No role grants it.');
    assert.equal(current(), null);
  });
});

describe('the current patient in the menu', () => {
  it('gives the screen run handlers the current patient', () => {
    const { shell, ran } = harness(
      { permissions: ['chart.view'], screen: 'schedule' },
      ['open_patient_chart'],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    shell.press('c');
    assert.equal(ran.length, 1);
    assert.equal(ran[0]?.name, 'open_patient_chart');
    assert.deepEqual(ran[0]?.ctx.current, NO_ONE);
  });

  it('clears the current patient with p x', () => {
    const { shell, current, overlay } = harness({ permissions: [], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    shell.press('x');
    assert.equal(current(), null);
    assert.equal(overlay().type, 'closed');
  });

  it('does not run a patient row when there is no current patient', () => {
    const { shell, ran, current } = harness({ permissions: ['chart.view'], screen: 'schedule' }, ['open_patient_chart']);
    shell.open();
    shell.press('p');
    shell.press('c');
    assert.deepEqual(ran, []);
    assert.equal(current(), null);
  });

  it('runs register from p r with no current patient', () => {
    const { shell, registered, current } = harness({ permissions: ['patient.edit', 'patient.view'], screen: 'schedule' }, []);
    shell.open();
    shell.press('p');
    shell.press('r');
    assert.equal(registered(), 1);
    assert.equal(current(), null);
  });

  it('runs insurance from p i and the card from p d with a current patient', () => {
    const { shell, shellRan } = harness({ permissions: ['patient.edit', 'patient.view'], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    shell.press('i');
    shell.open();
    shell.press('p');
    shell.press('d');
    assert.deepEqual(shellRan, ['add_insurance', 'show_patient_card']);
  });

  it('runs the predetermination flow from p e for a holder of patient.edit with a current patient', () => {
    const { shell, shellRan } = harness(
      { permissions: ['patient.edit', 'claim.view', 'chart.view'], screen: 'schedule' },
      [],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    shell.press('e');
    assert.deepEqual(shellRan, ['record_predetermination']);
  });

  it('dims p e naming patient.edit and runs nothing without it', () => {
    const { shell, shellRan, overlay } = harness({ permissions: ['patient.view'], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const rows = new Map(screen.rows.map((row) => [row.id, row]));
    assert.equal(rows.get('patient.predetermination')?.dimmed, true);
    assert.equal(rows.get('patient.predetermination')?.permission, 'patient.edit');
    shell.press('e');
    assert.deepEqual(shellRan, []);
  });

  it('dims p e naming the first missing permission among patient.edit, claim.view and chart.view and runs nothing', () => {
    const missing = (permissions: string[]) => {
      const { shell, shellRan, overlay } = harness({ permissions, screen: 'schedule' }, [], {}, null, NO_ONE);
      shell.open();
      shell.press('p');
      const opened = overlay();
      if (opened.type !== 'menu') throw new Error('expected a menu');
      const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
      const row = screen.rows.find((candidate) => candidate.id === 'patient.predetermination');
      shell.press('e');
      return { dimmed: row?.dimmed, permission: row?.permission, ran: shellRan };
    };
    assert.deepEqual(missing(['patient.edit', 'claim.view']), { dimmed: true, permission: 'chart.view', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'chart.view']), { dimmed: true, permission: 'claim.view', ran: [] });
    assert.deepEqual(missing(['claim.view', 'chart.view']), { dimmed: true, permission: 'patient.edit', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'claim.view', 'chart.view']), {
      dimmed: false,
      permission: undefined,
      ran: ['record_predetermination'],
    });
  });

  it('runs p q for a holder of patient.edit, patient.view and chart.view and dims naming the first missing permission', () => {
    const missing = (permissions: string[]) => {
      const { shell, shellRan, overlay } = harness({ permissions, screen: 'schedule' }, [], {}, null, NO_ONE);
      shell.open();
      shell.press('p');
      const opened = overlay();
      if (opened.type !== 'menu') throw new Error('expected a menu');
      const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
      const row = screen.rows.find((candidate) => candidate.id === 'patient.predetermination_request');
      shell.press('q');
      return { dimmed: row?.dimmed, permission: row?.permission, ran: shellRan };
    };
    assert.deepEqual(missing(['patient.edit', 'patient.view']), { dimmed: true, permission: 'chart.view', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'chart.view']), { dimmed: true, permission: 'patient.view', ran: [] });
    assert.deepEqual(missing(['patient.view', 'chart.view']), { dimmed: true, permission: 'patient.edit', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'patient.view', 'chart.view']), {
      dimmed: false,
      permission: undefined,
      ran: ['request_predetermination'],
    });
  });

  it('runs p u for a holder of patient.edit and patient.view and p v for patient.edit and schedule.view', () => {
    const { shell, shellRan } = harness(
      { permissions: ['patient.edit', 'patient.view', 'schedule.view'], screen: 'schedule' },
      [],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    shell.press('u');
    shell.open();
    shell.press('p');
    shell.press('v');
    assert.deepEqual(shellRan, ['update_person_details', 'set_provider_of_record']);
  });

  it('dims p u and p v naming the first permission their whole flow needs and runs nothing', () => {
    const missing = (permissions: string[], key: string, id: string) => {
      const { shell, shellRan, overlay } = harness({ permissions, screen: 'schedule' }, [], {}, null, NO_ONE);
      shell.open();
      shell.press('p');
      const opened = overlay();
      if (opened.type !== 'menu') throw new Error('expected a menu');
      const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
      const row = screen.rows.find((candidate) => candidate.id === id);
      shell.press(key);
      return { dimmed: row?.dimmed, permission: row?.permission, ran: shellRan };
    };
    assert.deepEqual(missing(['patient.view'], 'u', 'patient.update'), { dimmed: true, permission: 'patient.edit', ran: [] });
    assert.deepEqual(missing(['patient.edit'], 'u', 'patient.update'), { dimmed: true, permission: 'patient.view', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'patient.view'], 'u', 'patient.update'), {
      dimmed: false,
      permission: undefined,
      ran: ['update_person_details'],
    });
    assert.deepEqual(missing(['schedule.view'], 'v', 'patient.provider'), { dimmed: true, permission: 'patient.edit', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'patient.view'], 'v', 'patient.provider'), {
      dimmed: true,
      permission: 'schedule.view',
      ran: [],
    });
    assert.deepEqual(missing(['patient.edit', 'schedule.view'], 'v', 'patient.provider'), {
      dimmed: false,
      permission: undefined,
      ran: ['set_provider_of_record'],
    });
    assert.deepEqual(missing(['patient.view'], 'h', 'patient.recall_plan'), { dimmed: true, permission: 'patient.edit', ran: [] });
    assert.deepEqual(missing(['patient.edit'], 'h', 'patient.recall_plan'), { dimmed: true, permission: 'patient.view', ran: [] });
    assert.deepEqual(missing(['patient.edit', 'patient.view'], 'h', 'patient.recall_plan'), {
      dimmed: false,
      permission: undefined,
      ran: ['set_recall_plan'],
    });
  });

  it('dims p v naming schedule.view when it is held elsewhere but not at the office the providers are read from, and leaves p u enabled', () => {
    const { shell, shellRan, overlay } = harness(
      { permissions: ['patient.edit', 'patient.view', 'schedule.view'], officePermissions: ['patient.edit'], screen: 'chart' },
      [],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const dimmed = (id: string) => screen.rows.find((row) => row.id === id)?.dimmed;
    assert.deepEqual([dimmed('patient.provider'), dimmed('patient.update')], [true, false]);
    assert.equal(screen.rows.find((row) => row.id === 'patient.provider')?.permission, 'schedule.view');
    shell.press('v');
    shell.press('u');
    assert.deepEqual(shellRan, ['update_person_details']);
  });

  it('leaves p i, p e and p u enabled on the day book when patient.edit is held only at another office, and dims p v naming schedule.view', () => {
    const { shell, shellRan, overlay } = harness(
      {
        permissions: ['patient.edit', 'patient.view', 'claim.view', 'chart.view', 'schedule.view'],
        officePermissions: ['chart.view'],
        screen: 'schedule',
      },
      [],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const rows = new Map(screen.rows.map((row) => [row.id, row]));
    assert.deepEqual(
      ['patient.insurance', 'patient.verify_coverage', 'patient.predetermination', 'patient.update', 'patient.provider'].map((id) => rows.get(id)?.dimmed),
      [false, false, false, false, true],
    );
    assert.equal(rows.get('patient.provider')?.permission, 'schedule.view');
    for (const key of ['i', 'y', 'e', 'u', 'v']) {
      shell.open();
      shell.press('p');
      shell.press(key);
    }
    assert.deepEqual(shellRan, ['add_insurance', 'verify_coverage', 'record_predetermination', 'update_person_details']);
  });

  it('dims office-scoped schedule and money rows on the day book when the permission is held only at another office', () => {
    const { shell, overlay } = harness(
      { permissions: ['schedule.book', 'schedule.flow', 'money.charge'], officePermissions: [], screen: 'schedule' },
      [],
      {},
      null,
      NO_ONE,
    );
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const book = screen.rows.find((row) => row.id === 'patient.book');
    assert.deepEqual([book?.dimmed, book?.permission], [true, 'schedule.book']);
  });

  describe('emergency visit now on p g', () => {
    const BOOK = ['schedule.book'];

    function row(
      permissions: string[],
      emergencyTypes: number | null,
      patient: CurrentPatient | null,
      officePermissions: string[] = permissions,
    ) {
      const made = harness({ permissions, officePermissions, screen: 'schedule' }, [], {}, null, patient);
      made.setEmergencyTypes(emergencyTypes);
      made.shell.open();
      made.shell.press('p');
      const opened = made.overlay();
      if (opened.type !== 'menu') throw new Error('expected a menu');
      const screen = menuScreen(registry, opened, made.shell.ctx(), made.shell.handlers(), made.shell.rootTitle());
      const found = screen.rows.find((candidate) => candidate.id === 'patient.emergency');
      made.shell.press('g');
      return { ...made, found };
    }

    it('runs for a current patient who holds schedule.book at the office when an emergency type is set up', () => {
      const { found, shellRan } = row(BOOK, 1, NO_ONE);
      assert.deepEqual([found?.label, found?.key, found?.dimmed, found?.disabled], ['Emergency visit now', 'g', false, undefined]);
      assert.deepEqual(shellRan, ['emergency_visit']);
    });

    it('runs while the number of emergency types is not known yet, leaving the flow to say so', () => {
      const { found, shellRan } = row(BOOK, null, NO_ONE);
      assert.equal(found?.disabled, undefined);
      assert.deepEqual(shellRan, ['emergency_visit']);
    });

    it('is disabled with the exact sentence when no emergency type is set up, and runs nothing', () => {
      const { found, shellRan } = row(BOOK, 0, NO_ONE);
      assert.deepEqual([found?.disabled, found?.reason], [true, 'No emergency visit type is set up.']);
      assert.deepEqual(shellRan, []);
    });

    it('is disabled asking for a patient first when there is none, even with no emergency type either', () => {
      const { found, shellRan } = row(BOOK, 0, null);
      assert.deepEqual([found?.disabled, found?.reason], [true, 'Find a patient first']);
      assert.deepEqual(shellRan, []);
    });

    it('dims naming schedule.book when the user lacks it, and runs nothing', () => {
      const { found, shellRan } = row([], 2, NO_ONE);
      assert.deepEqual([found?.dimmed, found?.permission], [true, 'schedule.book']);
      assert.deepEqual(shellRan, []);
    });

    it('dims naming schedule.book when it is held only at another office', () => {
      const { found, shellRan } = row(BOOK, 2, NO_ONE, []);
      assert.deepEqual([found?.dimmed, found?.permission], [true, 'schedule.book']);
      assert.deepEqual(shellRan, []);
    });
  });

  it('disables p i and p d with the reason when there is no current patient', () => {
    const { shell, shellRan, overlay } = harness({ permissions: ['patient.edit', 'patient.view'], screen: 'schedule' }, []);
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const rows = new Map(screen.rows.map((row) => [row.id, row]));
    assert.equal(rows.get('patient.insurance')?.reason, 'Find a patient first');
    assert.equal(rows.get('patient.details')?.reason, 'Find a patient first');
    assert.equal(rows.get('patient.predetermination')?.reason, 'Find a patient first');
    assert.equal(rows.get('patient.predetermination_request')?.reason, 'Find a patient first');
    shell.press('i');
    shell.press('d');
    assert.deepEqual(shellRan, []);
  });

  it('runs the ledger from p l with a current patient and the money.view_ledger permission', () => {
    const { shell, shellRan } = harness({ permissions: ['money.view_ledger'], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    shell.press('l');
    assert.deepEqual(shellRan, ['show_ledger']);
  });

  it('disables p l with the reason when there is no current patient and runs nothing', () => {
    const { shell, shellRan, overlay } = harness({ permissions: ['money.view_ledger'], screen: 'schedule' }, []);
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const row = screen.rows.find((entry) => entry.id === 'patient.ledger');
    assert.equal(row?.disabled, true);
    assert.equal(row?.reason, 'Find a patient first');
    shell.press('l');
    assert.deepEqual(shellRan, []);
  });

  it('dims p l and names money.view_ledger when the user lacks it, and runs nothing', () => {
    const { shell, shellRan, overlay } = harness({ permissions: [], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    const opened = overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle());
    const row = screen.rows.find((entry) => entry.id === 'patient.ledger');
    assert.equal(row?.dimmed, true);
    assert.equal(row?.permission, 'money.view_ledger');
    shell.press('l');
    const denied = overlay();
    assert.equal(denied.type === 'menu' ? denied.denied : null, 'money.view_ledger');
    assert.deepEqual(shellRan, []);
  });

  it('offers the ledger card rows only while the ledger is open', () => {
    const ctx: MenuContext = { permissions: ['money.charge', 'money.receive'], screen: 'schedule' };
    const { shell, setLedgerOpen, overlay } = harness(ctx, [], {}, null, NO_ONE);
    const rootIds = () => {
      shell.close();
      shell.open();
      const opened = overlay();
      if (opened.type !== 'menu') throw new Error('expected a menu');
      return menuScreen(registry, opened, shell.ctx(), shell.handlers(), shell.rootTitle()).rows.map((row) => row.id);
    };
    assert.equal(rootIds().includes('ledger'), false);
    setLedgerOpen(true);
    assert.equal(rootIds().includes('ledger'), true);
  });

  it('asks to confirm before the charges from c and takes the payment from p when the ledger is open', () => {
    const ctx: MenuContext = { permissions: ['money.charge', 'money.receive'], screen: 'schedule' };
    const { shell, shellRan, setLedgerOpen, overlay } = harness(ctx, [], {}, null, NO_ONE);
    setLedgerOpen(true);
    shell.summon('ledger.charge');
    assert.deepEqual(shellRan, []);
    const asking = overlay();
    assert.equal(asking.type === 'menu' ? asking.confirmId : null, 'ledger.charge');
    shell.confirm();
    assert.deepEqual(shellRan, ['ledger_charge']);
    shell.summon('ledger.payment');
    assert.deepEqual(shellRan, ['ledger_charge', 'ledger_payment']);
  });

  it('runs refund under money.refund and un-apply under money.receive, each refused naming the other permission when it is missing', () => {
    const refunder = harness({ permissions: ['money.refund'], screen: 'schedule' }, [], {}, null, NO_ONE);
    refunder.setLedgerOpen(true);
    refunder.shell.summon('ledger.refund');
    refunder.shell.summon('ledger.unapply');
    assert.deepEqual(refunder.shellRan, ['ledger_refund']);
    const denied = refunder.overlay();
    assert.equal(denied.type === 'menu' ? denied.denied : null, 'money.receive');
    const receiver = harness({ permissions: ['money.receive'], screen: 'schedule' }, [], {}, null, NO_ONE);
    receiver.setLedgerOpen(true);
    receiver.shell.summon('ledger.unapply');
    receiver.shell.summon('ledger.refund');
    assert.deepEqual(receiver.shellRan, ['ledger_unapply']);
    const refused = receiver.overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'money.refund');
  });

  it('refuses the ledger card rows with the permission named when the user lacks money.charge or money.receive', () => {
    for (const [route, permission] of [
      ['ledger.charge', 'money.charge'],
      ['ledger.payment', 'money.receive'],
    ]) {
      const held = permission === 'money.charge' ? ['money.receive'] : ['money.charge'];
      const { shell, shellRan, setLedgerOpen, overlay } = harness({ permissions: held, screen: 'schedule' }, [], {}, null, NO_ONE);
      setLedgerOpen(true);
      shell.summon(route);
      const denied = overlay();
      assert.equal(denied.type === 'menu' ? denied.denied : null, permission);
      assert.deepEqual(shellRan, []);
    }
  });

  it('runs reverse from x only when the highlighted row allows it and the user holds money.reverse_own', () => {
    const allowed = harness({ permissions: ['money.reverse_own'], screen: 'schedule' }, [], {}, null, NO_ONE);
    allowed.setLedgerOpen(true);
    allowed.setLedgerRowActions(['reverse']);
    allowed.shell.summon('ledger.reverse');
    assert.deepEqual(allowed.shellRan, ['ledger_reverse']);

    const blocked = harness({ permissions: ['money.reverse_own'], screen: 'schedule' }, [], {}, null, NO_ONE);
    blocked.setLedgerOpen(true);
    blocked.shell.summon('ledger.reverse');
    assert.deepEqual(blocked.shellRan, []);

    const denied = harness({ permissions: ['money.receive'], screen: 'schedule' }, [], {}, null, NO_ONE);
    denied.setLedgerOpen(true);
    denied.setLedgerRowActions(['reverse']);
    denied.shell.summon('ledger.reverse');
    const refused = denied.overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'money.reverse_own');
    assert.deepEqual(denied.shellRan, []);
  });

  it('runs the statement from the card key only while the ledger is open', () => {
    const { shell, shellRan, setLedgerOpen } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.summon('ledger.statement');
    assert.deepEqual(shellRan, []);
    setLedgerOpen(true);
    shell.summon('ledger.statement');
    assert.deepEqual(shellRan, ['ledger_statement']);
  });

  it('does not run the ledger card rows while the ledger is closed', () => {
    const { shell, shellRan } = harness({ permissions: ['money.charge', 'money.receive'], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.summon('ledger.charge');
    shell.summon('ledger.payment');
    shell.confirm();
    assert.deepEqual(shellRan, []);
  });

  it('opens the day sheet from d s only with report.production and reports the denial otherwise', () => {
    const allowed = harness({ permissions: ['report.production', 'report.financial'], screen: 'schedule' }, []);
    allowed.shell.open();
    allowed.shell.press('d');
    allowed.shell.press('s');
    assert.deepEqual(allowed.shellRan, ['show_day_sheet']);
    const denied = harness({ permissions: [], screen: 'schedule' }, []);
    denied.shell.open();
    denied.shell.press('d');
    const opened = denied.overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const row = menuScreen(registry, opened, denied.shell.ctx(), denied.shell.handlers(), denied.shell.rootTitle()).rows.find(
      (entry) => entry.id === 'dayend.sheet',
    );
    assert.equal(row?.dimmed, true);
    assert.equal(row?.permission, 'report.production');
    denied.shell.press('s');
    const refused = denied.overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'report.production');
    assert.deepEqual(denied.shellRan, []);
  });

  it('refuses the day sheet from d s without report.financial and sends no read', () => {
    const { shell, shellRan, overlay } = harness(
      { permissions: ['report.production', 'money.deposit'], screen: 'schedule' },
      [],
    );
    shell.open();
    shell.press('d');
    shell.press('s');
    const refused = overlay();
    if (refused.type !== 'menu') throw new Error('expected a menu');
    assert.equal(refused.denied, 'report.financial');
    const screen = menuScreen(registry, refused, shell.ctx(), shell.handlers(), shell.rootTitle());
    assert.equal(screen.denied, 'Needs report.financial. No role grants it.');
    assert.deepEqual(shellRan, []);
  });

  it('runs deposit and close from d d and d c with their permissions and dims each row without its own', () => {
    const allowed = harness({ permissions: ['money.deposit', 'report.production', 'report.financial', 'money.close_period'], screen: 'schedule' }, []);
    allowed.shell.open();
    allowed.shell.press('d');
    allowed.shell.press('d');
    allowed.shell.open();
    allowed.shell.press('d');
    allowed.shell.press('c');
    assert.deepEqual(allowed.shellRan, ['deposit_funds', 'close_books']);
    const onlyDeposit = harness({ permissions: ['money.deposit'], screen: 'schedule' }, []);
    onlyDeposit.shell.open();
    onlyDeposit.shell.press('d');
    onlyDeposit.shell.press('c');
    const refused = onlyDeposit.overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'money.close_period');
    assert.deepEqual(onlyDeposit.shellRan, []);
    const onlyClose = harness({ permissions: ['money.close_period'], screen: 'schedule' }, []);
    onlyClose.shell.open();
    onlyClose.shell.press('d');
    onlyClose.shell.press('d');
    const denied = onlyClose.overlay();
    assert.equal(denied.type === 'menu' ? denied.denied : null, 'money.deposit');
    assert.deepEqual(onlyClose.shellRan, []);
  });

  it('runs print and the day step from the card keys only while the day sheet card is open', () => {
    const { shell, shellRan, setDaySheetOpen } = harness({ permissions: ['report.production'], screen: 'schedule' }, []);
    shell.summon('dayend.print');
    shell.summon('dayend.day');
    assert.deepEqual(shellRan, []);
    setDaySheetOpen(true);
    shell.summon('dayend.print');
    shell.summon('dayend.day');
    assert.deepEqual(shellRan, ['print_day_sheet', 'choose_day_sheet_day']);
  });

  it('runs the period, print and export rows from the card keys only while a report card is open', () => {
    const { shell, shellRan, setReportOpen } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.summon('report.period');
    shell.summon('report.print');
    shell.summon('report.export');
    assert.deepEqual(shellRan, []);
    setReportOpen(true);
    shell.summon('report.period');
    shell.summon('report.print');
    shell.summon('report.export');
    assert.deepEqual(shellRan, ['choose_report_period', 'print_report', 'report_export']);
  });

  it('runs the filter row only while the open report declares a filter', () => {
    const { shell, shellRan, setReportOpen, setReportRow } = harness({ permissions: [], screen: 'schedule' }, []);
    setReportOpen(true);
    shell.summon('report.filter');
    assert.deepEqual(shellRan, []);
    setReportRow([], false, true);
    shell.summon('report.filter');
    assert.deepEqual(shellRan, ['choose_report_filter']);
  });

  it('runs open row from Enter only on a row that has a drill', () => {
    const { shell, shellRan, setReportOpen, setReportRow } = harness({ permissions: [], screen: 'schedule' }, []);
    setReportOpen(true);
    setReportRow([]);
    shell.summon('report.drill');
    assert.deepEqual(shellRan, []);
    setReportRow(['patient']);
    shell.summon('report.drill');
    assert.deepEqual(shellRan, []);
    setReportRow(['drill']);
    shell.summon('report.drill');
    assert.deepEqual(shellRan, ['drill_report_row']);
  });

  it('runs back from Backspace only while the report card shows a drill', () => {
    const { shell, shellRan, setReportOpen, setReportRow } = harness({ permissions: [], screen: 'schedule' }, []);
    setReportOpen(true);
    shell.summon('report.back');
    assert.deepEqual(shellRan, []);
    setReportRow([], true);
    shell.summon('report.back');
    assert.deepEqual(shellRan, ['report_back']);
    setReportOpen(false);
    shell.summon('report.back');
    assert.deepEqual(shellRan, ['report_back']);
  });

  it('runs open patient from o only on a row that has a patient', () => {
    const { shell, shellRan, setReportOpen, setReportRow } = harness({ permissions: [], screen: 'schedule' }, []);
    setReportOpen(true);
    setReportRow(['drill']);
    shell.summon('report.open');
    assert.deepEqual(shellRan, []);
    setReportRow(['patient']);
    shell.summon('report.open');
    assert.deepEqual(shellRan, ['open_report_patient']);
  });

  it('runs the report list from t on every screen and the worklist list from g w on the schedule and the chart', () => {
    for (const screen of ['schedule', 'chart']) {
      const { shell, shellRan } = harness({ permissions: ['claim.view'], screen }, []);
      shell.open();
      shell.press('t');
      shell.open();
      shell.press('g');
      shell.press('w');
      assert.deepEqual(shellRan, ['show_reports', 'show_worklists'], screen);
    }
  });

  it('runs the claims card from p m with a current patient and the claim.view permission', () => {
    const { shell, shellRan } = harness({ permissions: ['claim.view'], screen: 'schedule' }, [], {}, null, NO_ONE);
    shell.open();
    shell.press('p');
    shell.press('m');
    assert.deepEqual(shellRan, ['show_claims']);
  });

  it('dims p m naming claim.view without it, and disables it with the reason when no patient is current', () => {
    const denied = harness({ permissions: [], screen: 'schedule' }, [], {}, null, NO_ONE);
    denied.shell.open();
    denied.shell.press('p');
    denied.shell.press('m');
    const refused = denied.overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'claim.view');
    assert.deepEqual(denied.shellRan, []);
    const alone = harness({ permissions: ['claim.view'], screen: 'schedule' }, []);
    alone.shell.open();
    alone.shell.press('p');
    const opened = alone.overlay();
    if (opened.type !== 'menu') throw new Error('expected a menu');
    const row = menuScreen(registry, opened, alone.shell.ctx(), alone.shell.handlers(), alone.shell.rootTitle()).rows.find(
      (entry) => entry.id === 'patient.claims',
    );
    assert.equal(row?.reason, 'Find a patient first');
    alone.shell.press('m');
    assert.deepEqual(alone.shellRan, []);
  });

  it('offers the claims card rows only while the claims card is open, under root c', () => {
    const ctx: MenuContext = { permissions: ['claim.view', 'claim.prepare'], screen: 'schedule' };
    const { shell, setClaims, shellRan, overlay } = harness(ctx, [], {}, null, NO_ONE);
    const rootIds = () => {
      shell.close();
      shell.open();
      const open = overlay();
      if (open.type !== 'menu') throw new Error('expected a menu');
      return menuScreen(registry, open, shell.ctx(), shell.handlers(), shell.rootTitle()).rows.map((row) => row.id);
    };
    assert.equal(rootIds().includes('claims'), false);
    setClaims(true, ['submit']);
    assert.equal(rootIds().includes('claims'), true);
    shell.press('c');
    shell.press('n');
    assert.deepEqual(shellRan, ['claims_new']);
  });

  it('enables Submit, Post EOB and Close only from the highlighted claim allowed actions', () => {
    const permissions = ['claim.view', 'claim.prepare', 'claim.adjudicate'];
    const attempt = (actions: readonly string[], route: string): string[] => {
      const { shell, setClaims, shellRan } = harness({ permissions, screen: 'schedule' }, []);
      setClaims(true, actions);
      shell.summon(route);
      shell.confirm();
      return shellRan;
    };
    assert.deepEqual(attempt([], 'claims.submit'), []);
    assert.deepEqual(attempt(['post_eob', 'close'], 'claims.submit'), []);
    assert.deepEqual(attempt(['submit'], 'claims.submit'), ['claims_submit']);
    assert.deepEqual(attempt(['submit', 'close'], 'claims.eob'), []);
    assert.deepEqual(attempt(['post_eob'], 'claims.eob'), ['claims_eob']);
    assert.deepEqual(attempt(['submit', 'post_eob'], 'claims.close'), []);
    assert.deepEqual(attempt(['close'], 'claims.close'), ['claims_close']);
    assert.deepEqual(attempt(['submit', 'post_eob', 'close', 'discard'], 'claims.refuse'), []);
    assert.deepEqual(attempt(['reject'], 'claims.refuse'), ['claims_refuse']);
    assert.deepEqual(attempt(['deny'], 'claims.refuse'), ['claims_refuse']);
    assert.deepEqual(attempt(['submit', 'post_eob', 'close'], 'claims.discard'), []);
    assert.deepEqual(attempt(['discard'], 'claims.discard'), ['claims_discard']);
    assert.deepEqual(attempt(['submit', 'post_eob', 'close', 'discard'], 'claims.amend'), []);
    assert.deepEqual(attempt(['replace'], 'claims.amend'), ['claims_replace']);
  });

  it('runs Fix only when a problem is fixable and names chart.correct_own when the permission is missing', () => {
    const attempt = (permissions: string[], fixable: boolean) => {
      const { shell, setClaims, shellRan, overlay } = harness({ permissions, screen: 'schedule' }, []);
      setClaims(true, ['submit'], fixable);
      shell.open();
      shell.press('c');
      shell.summon('claims.fix');
      const open = overlay();
      return { ran: shellRan, denied: open.type === 'menu' ? open.denied : null };
    };
    assert.deepEqual(attempt(['claim.view', 'chart.correct_own'], true).ran, ['claims_fix']);
    assert.deepEqual(attempt(['claim.view', 'chart.correct_own'], false).ran, []);
    assert.deepEqual(attempt(['claim.view'], true), { ran: [], denied: 'chart.correct_own' });
  });

  it('refuses New claim naming claim.prepare, and Post EOB and Close naming claim.adjudicate', () => {
    const deniedFor = (route: string, actions: readonly string[]): string | null => {
      const { shell, setClaims, shellRan, overlay } = harness({ permissions: ['claim.view'], screen: 'schedule' }, []);
      setClaims(true, actions);
      shell.open();
      shell.press('c');
      shell.summon(route);
      const open = overlay();
      assert.deepEqual(shellRan, []);
      return open.type === 'menu' ? open.denied : null;
    };
    assert.equal(deniedFor('claims.new', []), 'claim.prepare');
    assert.equal(deniedFor('claims.submit', ['submit']), 'claim.prepare');
    assert.equal(deniedFor('claims.eob', ['post_eob']), 'claim.adjudicate');
    assert.equal(deniedFor('claims.close', ['close']), 'claim.adjudicate');
    assert.equal(deniedFor('claims.discard', ['discard']), 'claim.prepare');
    assert.equal(deniedFor('claims.amend', ['replace']), 'claim.prepare');
  });

  it('runs the break-glass reviews card from g v for a reviewer on the day book and on the chart', () => {
    for (const screen of ['schedule', 'chart']) {
      const { shell, shellRan } = harness({ permissions: ['breakglass.review'], screen }, []);
      shell.open();
      shell.press('g');
      shell.press('v');
      assert.deepEqual([screen, shellRan], [screen, ['show_break_glass_reviews']]);
    }
  });

  it('dims g v naming breakglass.review without it and does not open the card', () => {
    const { shell, shellRan, overlay } = harness({ permissions: ['chart.view', 'schedule.view'], screen: 'schedule' }, []);
    shell.open();
    shell.press('g');
    shell.press('v');
    const refused = overlay();
    assert.equal(refused.type === 'menu' ? refused.denied : null, 'breakglass.review');
    assert.deepEqual(shellRan, []);
  });

  it('labels the g v row with the pending and overdue counts', () => {
    const { shell, setReviews, overlay } = harness({ permissions: ['breakglass.review'], screen: 'schedule' }, []);
    const label = () => {
      shell.close();
      shell.open();
      shell.press('g');
      const open = overlay();
      if (open.type !== 'menu') throw new Error('expected a menu');
      return menuScreen(registry, open, shell.ctx(), shell.handlers(), shell.rootTitle()).rows.find((row) => row.id === 'goto.reviews')?.label;
    };
    assert.equal(label(), 'Break-glass reviews');
    setReviews(false, [], false, { pending: 3, overdue: 2 });
    assert.equal(label(), 'Break-glass reviews 3 · 2 overdue');
  });

  it('offers the review rows only while the reviews card is open, under root e', () => {
    const { shell, setReviews, shellRan, overlay } = harness({ permissions: ['breakglass.review'], screen: 'schedule' }, []);
    const rootIds = () => {
      shell.close();
      shell.open();
      const open = overlay();
      if (open.type !== 'menu') throw new Error('expected a menu');
      return menuScreen(registry, open, shell.ctx(), shell.handlers(), shell.rootTitle()).rows.map((row) => row.id);
    };
    assert.equal(rootIds().includes('reviews'), false);
    setReviews(true, ['review', 'flag'], true);
    assert.equal(rootIds().includes('reviews'), true);
    shell.press('e');
    shell.press('r');
    assert.deepEqual(shellRan, ['reviews_review']);
  });

  it('runs Mark reviewed and Flag only from the highlighted use allowed actions, and Undo only when the card reviewed something', () => {
    const attempt = (actions: readonly string[], undoable: boolean, route: string): string[] => {
      const { shell, setReviews, shellRan } = harness({ permissions: ['breakglass.review'], screen: 'schedule' }, []);
      setReviews(true, actions, undoable);
      shell.summon(route);
      return shellRan;
    };
    assert.deepEqual(attempt([], true, 'reviews.review'), []);
    assert.deepEqual(attempt(['flag'], true, 'reviews.review'), []);
    assert.deepEqual(attempt(['review'], false, 'reviews.review'), ['reviews_review']);
    assert.deepEqual(attempt(['review'], true, 'reviews.flag'), []);
    assert.deepEqual(attempt(['flag'], false, 'reviews.flag'), ['reviews_flag']);
    assert.deepEqual(attempt(['review', 'flag'], false, 'reviews.undo'), []);
    assert.deepEqual(attempt([], true, 'reviews.undo'), ['reviews_undo']);
  });

  it('refuses Mark reviewed, Flag and Undo naming breakglass.review when it is missing', () => {
    for (const route of ['reviews.review', 'reviews.flag', 'reviews.undo']) {
      const { shell, setReviews, shellRan, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
      setReviews(true, ['review', 'flag'], true);
      shell.open();
      shell.press('e');
      shell.summon(route);
      const open = overlay();
      assert.deepEqual([route, shellRan, open.type === 'menu' ? open.denied : null], [route, [], 'breakglass.review']);
    }
  });

  it('makes a registered patient current and opens the patient menu', () => {
    const { shell, current, overlay } = harness({ permissions: [], screen: 'schedule' }, []);
    shell.openPatient(NO_ONE);
    assert.equal(current()?.patientId, 'patient-9');
    const open = overlay();
    assert.equal(open.type, 'menu');
    assert.deepEqual(open.type === 'menu' ? open.stack.map((frame) => frame.menuId) : [], ['', 'patient']);
  });

  it('lets the shell own privacy and reports it in the context', () => {
    const { shell, privacy } = harness({ permissions: [], screen: 'schedule', privacy: false }, []);
    assert.equal(shell.ctx().privacy, false);
    shell.open();
    shell.press('v');
    shell.press('h');
    assert.equal(privacy(), true);
    assert.equal(shell.ctx().privacy, true);
  });
});

describe('space on every screen', () => {
  it('leaves Space alone on a screen with no space handler, so bare Space never opens the menu', () => {
    const { shell } = harness({ permissions: [], screen: 'schedule' }, []);
    assert.equal(shell.space(null), 'pass');
  });

  it('defers to the screen space handler', () => {
    const { shell } = harness({ permissions: [], screen: 'chart' }, [], { space: () => 'handled' });
    assert.equal(shell.space(null), 'handled');
  });
});

it('the shell office overrides screen context and survives screen and patient changes', () => {
  const ctx: MenuContext = { permissions: [], screen: 'schedule', officeId: 'first' };
  const h = harness(ctx, []);
  assert.equal(h.shell.ctx().officeId, null);
  h.setOfficeId('second');
  assert.equal(h.shell.ctx().officeId, 'second');
  ctx.screen = 'chart';
  h.shell.openPatient(NO_ONE);
  assert.equal(h.shell.ctx().officeId, 'second');
  ctx.screen = 'schedule';
  assert.equal(h.shell.ctx().officeId, 'second');
});

describe('menu wait', () => {
  const CTX: MenuContext = { permissions: [], screen: 'schedule' };

  function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (reason: unknown) => void } {
    let resolve!: (value: T) => void;
    let reject!: (reason: unknown) => void;
    const promise = new Promise<T>((done, fail) => {
      resolve = done;
      reject = fail;
    });
    return { promise, resolve, reject };
  }

  async function settle(): Promise<void> {
    await new Promise((done) => setImmediate(done));
  }

  it('leaves an open menu alone while the read is pending and after it settles', async () => {
    const { shell, overlay } = harness(CTX, []);
    shell.open();
    const opened = overlay();
    const read = deferred<string>();
    const waited = shell.wait(read.promise);
    assert.equal(overlay(), opened);
    read.resolve('rows');
    assert.equal(await waited, 'rows');
    await settle();
    assert.equal(overlay(), opened);
  });

  it('shows working while a read is pending and closes when it resolves', async () => {
    const { shell, overlay } = harness(CTX, []);
    const read = deferred<string>();
    const waited = shell.wait(read.promise);
    assert.deepEqual(overlay(), { type: 'working' });
    assert.equal(shell.isOpen(), true);
    read.resolve('rows');
    assert.equal(await waited, 'rows');
    assert.deepEqual(overlay(), { type: 'closed' });
  });

  it('stays working until the second of two overlapping reads settles', async () => {
    const { shell, overlay } = harness(CTX, []);
    const first = deferred<string>();
    const second = deferred<string>();
    const waitedFirst = shell.wait(first.promise);
    const waitedSecond = shell.wait(second.promise);
    first.resolve('one');
    await waitedFirst;
    assert.deepEqual(overlay(), { type: 'working' });
    second.resolve('two');
    await waitedSecond;
    assert.deepEqual(overlay(), { type: 'closed' });
  });

  it('closes and passes the failure on when the read rejects', async () => {
    const { shell, overlay } = harness(CTX, []);
    const read = deferred<string>();
    const waited = shell.wait(read.promise);
    read.reject(new Error('read failed'));
    await assert.rejects(waited, /read failed/);
    assert.deepEqual(overlay(), { type: 'closed' });
  });

  it('rejects every pending read with MenuCancel on close and ignores them settling afterwards', { timeout: 1000 }, async () => {
    const { shell, overlay } = harness(CTX, []);
    const first = deferred<string>();
    const second = deferred<string>();
    const waitedFirst = shell.wait(first.promise);
    const waitedSecond = shell.wait(second.promise);
    shell.close();
    await assert.rejects(waitedFirst, MenuCancel);
    await assert.rejects(waitedSecond, MenuCancel);
    assert.deepEqual(overlay(), { type: 'closed' });
    shell.open();
    const opened = overlay();
    first.resolve('late');
    second.reject(new Error('late failure'));
    await settle();
    assert.equal(overlay(), opened);
  });

  it('shows working again for a read started after the earlier ones were cancelled', { timeout: 1000 }, async () => {
    const { shell, overlay } = harness(CTX, []);
    const first = deferred<string>();
    const cancelled = shell.wait(first.promise);
    shell.close();
    await assert.rejects(cancelled, MenuCancel);
    const next = deferred<string>();
    const waited = shell.wait(next.promise);
    first.resolve('late');
    await settle();
    assert.deepEqual(overlay(), { type: 'working' });
    next.resolve('rows');
    await waited;
    assert.deepEqual(overlay(), { type: 'closed' });
  });
});

describe('held keys', () => {
  const CTX: MenuContext = { permissions: [], screen: 'schedule' };
  const OPTIONS = [
    { id: 'first', label: 'First', key: '1' },
    { id: 'second', label: 'Second', key: '2' },
  ];
  const CONFIRM_OPTION = [{ id: 'post', label: 'Post it', key: 'y' }];
  const STILL_OPEN = 'still open';
  const LIMIT = { timeout: 1000 };

  function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (reason: unknown) => void } {
    let resolve!: (value: T) => void;
    let reject!: (reason: unknown) => void;
    const promise = new Promise<T>((done, fail) => {
      resolve = done;
      reject = fail;
    });
    return { promise, resolve, reject };
  }

  async function sleep(): Promise<void> {
    await new Promise((done) => setTimeout(done, 10));
  }

  async function outcome(step: Promise<unknown>): Promise<unknown> {
    await sleep();
    return Promise.race([step, Promise.resolve(STILL_OPEN)]);
  }

  async function untilIdle(step: Promise<unknown>): Promise<unknown> {
    await new Promise((done) => setImmediate(done));
    return Promise.race([step, Promise.resolve(STILL_OPEN)]);
  }

  function topFrame(overlay: Overlay) {
    return overlay.type === 'menu' ? overlay.stack[overlay.stack.length - 1] : undefined;
  }

  function holding(keys: readonly string[]) {
    const built = harness(CTX, []);
    const read = deferred<string>();
    const waited = built.shell.wait(read.promise);
    for (const key of keys) built.shell.hold(key);
    return { ...built, read, waited };
  }

  it('replays a held key into the first step once the read lands', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    read.resolve('rows');
    await waited;
    assert.equal(await shell.select(OPTIONS, { prompt: 'Pick' }), 'second');
  });

  it('holds at most eight keys', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding([...'abcdefghij']);
    read.resolve('rows');
    await waited;
    const typed = shell.input('Type');
    assert.equal(topFrame(overlay())?.filter, 'abcdefgh');
    shell.cancelPrompt();
    shell.cancelPrompt();
    await assert.rejects(typed, MenuCancel);
  });

  it('stops replay at a confirming step and does not answer it', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['y']);
    read.resolve('rows');
    await waited;
    const step = shell.select(CONFIRM_OPTION, { prompt: 'Post?', confirms: true });
    assert.equal(await outcome(step), STILL_OPEN);
    assert.equal(topFrame(overlay())?.confirms, true);
    shell.press('y');
    assert.equal(await step, 'post');
  });

  it('drops what is left at a confirming step so a later step does not get it', LIMIT, async () => {
    mock.timers.enable({ apis: ['setTimeout'] });
    try {
      const { shell, read, waited } = holding(['1', '2', 'y']);
      read.resolve('rows');
      await waited;
      assert.equal(await shell.select(OPTIONS, { prompt: 'Pick' }), 'first');
      const confirming = shell.select(CONFIRM_OPTION, { prompt: 'Post?', confirms: true });
      assert.equal(await untilIdle(confirming), STILL_OPEN);
      shell.press('y');
      await confirming;
      assert.equal(await untilIdle(shell.select(OPTIONS, { prompt: 'Pick again' })), STILL_OPEN);
    } finally {
      mock.timers.reset();
    }
  });

  it('does not replay a leftover key into a later flows first step', LIMIT, async () => {
    const { shell, read, waited } = holding(['1', '2']);
    read.resolve('rows');
    await waited;
    assert.equal(await shell.select(OPTIONS, { prompt: 'Pick' }), 'first');
    await sleep();
    assert.equal(await outcome(shell.select(OPTIONS, { prompt: 'Next flow' })), STILL_OPEN);
  });

  it('drops held keys one macrotask after the last read settles when no step was pushed', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    read.resolve('rows');
    await waited;
    await sleep();
    assert.equal(await outcome(shell.select(OPTIONS, { prompt: 'Late' })), STILL_OPEN);
  });

  it('keeps held keys while a read that started after the first settled is still pending', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    read.resolve('rows');
    await waited;
    const second = deferred<string>();
    const waitedSecond = shell.wait(second.promise);
    await sleep();
    second.resolve('more');
    await waitedSecond;
    assert.equal(await shell.select(OPTIONS, { prompt: 'Pick' }), 'second');
  });

  it('drops the rest when a held key is not taken by the step', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['F1', '2']);
    read.resolve('rows');
    await waited;
    const step = shell.select(OPTIONS, { prompt: 'Pick' });
    assert.equal(await outcome(step), STILL_OPEN);
    assert.equal(topFrame(overlay())?.filter, '');
  });

  it('drops the rest when a held key leaves the overlay as it was given', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['ArrowDown', 'x']);
    read.resolve('rows');
    await waited;
    const step = shell.select([], { prompt: 'Pick' });
    assert.equal(await outcome(step), STILL_OPEN);
    assert.equal(topFrame(overlay())?.filter, '');
  });

  it('drops held keys on close while a read is pending', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    shell.close();
    await assert.rejects(waited, MenuCancel);
    read.resolve('late');
    assert.equal(await outcome(shell.select(OPTIONS, { prompt: 'Pick' })), STILL_OPEN);
  });

  it('drops held keys when the read fails', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    read.reject(new Error('read failed'));
    await assert.rejects(waited, /read failed/);
    assert.equal(await outcome(shell.select(OPTIONS, { prompt: 'Pick' })), STILL_OPEN);
  });

  it('does not hold a Shift key', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['Shift', 'a']);
    read.resolve('rows');
    await waited;
    const typed = shell.input('Type');
    assert.equal(topFrame(overlay())?.filter, 'a');
    shell.cancelPrompt();
    shell.cancelPrompt();
    await assert.rejects(typed, MenuCancel);
  });

  it('stops replay at a confirming input step and drops the rest', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['a', 'b']);
    read.resolve('rows');
    await waited;
    const typed = shell.input('Reason', { confirms: true });
    assert.equal(topFrame(overlay())?.filter, '');
    shell.cancelPrompt();
    await assert.rejects(typed, MenuCancel);
  });

  it('stops replay at a confirming typed step and drops the rest', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['1', '2']);
    read.resolve('rows');
    await waited;
    const typed = shell.typed('Tooth', { kind: 'number', confirms: true });
    assert.equal(topFrame(overlay())?.filter, '');
    shell.cancelPrompt();
    await assert.rejects(typed, MenuCancel);
  });

  it('starts no flow and opens no menu from a held key that follows a held Backspace cancelling the first step', LIMIT, async () => {
    const { shell, overlay, ran, shellRan, read, waited } = holding(['Backspace', '?', 'u', 'q']);
    read.resolve('rows');
    await waited;
    await assert.rejects(shell.select(OPTIONS, { prompt: 'Reason' }), MenuCancel);
    assert.deepEqual(overlay(), { type: 'closed' });
    assert.deepEqual(ran, []);
    assert.deepEqual(shellRan, []);
  });

  it('carries nothing held past a confirming input step into the next input step', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['a', 'b']);
    read.resolve('rows');
    await waited;
    const reason = shell.input('Reason', { confirms: true });
    shell.press('r');
    shell.press('Enter');
    assert.equal(await reason, 'r');
    const next = shell.input('Next');
    assert.equal(topFrame(overlay())?.filter, '');
    shell.cancelPrompt();
    await assert.rejects(next, MenuCancel);
  });

  it('carries nothing held past a confirming typed step into the next typed step', LIMIT, async () => {
    const { shell, overlay, read, waited } = holding(['1', '2']);
    read.resolve('rows');
    await waited;
    const tooth = shell.typed('Tooth', { kind: 'number', confirms: true });
    shell.press('5');
    shell.press('Enter');
    assert.equal(await tooth, '5');
    const next = shell.typed('Other tooth', { kind: 'number' });
    assert.equal(topFrame(overlay())?.filter, '');
    shell.cancelPrompt();
    await assert.rejects(next, MenuCancel);
  });

  it('carries nothing held past a confirming input step into the next select step', LIMIT, async () => {
    const { shell, read, waited } = holding(['2']);
    read.resolve('rows');
    await waited;
    const reason = shell.input('Reason', { confirms: true });
    shell.press('Enter');
    await reason;
    assert.equal(await outcome(shell.select(OPTIONS, { prompt: 'Pick' })), STILL_OPEN);
  });
});

describe('menu shell Alt hold and execution', () => {
  it('tracks Alt only while the menu is open and clears on release, blur or menu close', () => {
    let overlay: Overlay = { type: 'closed' };
    const changes: boolean[] = [];
    const ran: string[] = [];
    const customRegistry = {
      today: {
        key: 't',
        glyph: 'sun',
        label: 'Today',
        run: 'goto_today',
        alt: { label: 'Open a day', run: 'open_day' },
      },
    };
    const contribution: MenuContribution = {
      run: {
        goto_today: { fn: () => ran.push('goto_today') },
        open_day: { fn: () => ran.push('open_day') },
      },
      ctx: () => ({ permissions: [], screen: 'schedule' }),
    };
    const base = harness({ permissions: [], screen: 'schedule' }, []);
    const shell = createMenuShell({
      read: () => overlay,
      write: (next) => {
        overlay = next;
      },
      onAltChange: (held) => changes.push(held),
      registry: () => customRegistry,
      contribution: () => contribution,
      people: { provider: () => [], found: () => null },
      signOut: () => {},
      officeId: () => null,
      current: () => null,
      setCurrent: () => {},
      privacy: () => false,
      togglePrivacy: () => {},
      registerPatient: () => {},
      addInsurance: () => {},
      verifyCoverage: () => {},
      recordPredetermination: () => {},
      requestPredetermination: () => {},
      bookEmergencyVisit: () => {},
      emergencyTypes: () => null,
      showPatientCard: () => {},
      updatePersonDetails: () => {},
      setProviderOfRecord: () => {},
      setTreatmentFollowUpOwner: () => {},
      setRecallPlan: () => {},
      setPatientReferral: () => {},
      setOutreachStop: () => {},
      manageCommunication: () => {},
      recordFollowUpCall: () => {},
      manageForms: () => {},
      mergePatient: () => {},
      ledgerOpen: () => false,
      ledgerRowActions: () => [],
      ledgerPlanActions: () => null,
      ledgerApplicableCredit: () => null,
      showLedger: () => {},
      manageMembership: () => {},
      postLedgerCharges: () => {},
      takeLedgerPayment: () => {},
      setUpLedgerPaymentPlan: () => {},
      endLedgerPaymentPlan: () => {},
      refundLedger: () => {},
      unapplyLedger: () => {},
      applyLedgerCredit: () => {},
      waiveLedgerFee: () => {},
      reverseLedgerRow: () => {},
      printStatement: () => {},
      printFamilyStatement: () => {},
      daySheetOpen: () => false,
      showDaySheet: () => {},
      printDaySheet: () => {},
      chooseDaySheetDay: () => {},
      reportOpen: () => false,
      reportRowActions: () => [],
      reportDrilled: () => false,
      reportFilterable: () => false,
      showReports: () => {},
      showWorklists: () => {},
      chooseReportPeriod: () => {},
      chooseReportFilter: () => {},
      drillReportRow: () => {},
      reportBack: () => {},
      openReportPatient: () => {},
      printReport: () => {},
      exportReport: () => {},
      depositFunds: () => {},
      closeBooks: () => {},
      reopenBooks: () => {},
      showCloseHistory: () => {},
      showMonthClose: () => {},
      importRemittance: () => {},
      claimsOpen: () => false,
      claimActions: () => [],
      claimFixable: () => false,
      claimRecoupable: () => false,
      showClaims: () => {},
      newClaim: () => {},
      attachClaim: () => {},
      submitClaim: () => {},
      postClaimEob: () => {},
      recoupClaim: () => {},
      unpostClaim: () => {},
      closeClaim: () => {},
      refuseClaim: () => {},
      discardClaim: () => {},
      replaceClaim: () => {},
      fixClaim: () => {},
      reviewsOpen: () => false,
      reviewActions: () => [],
      reviewUndoable: () => false,
      reviewCounts: () => NO_REVIEWS,
      showReviews: () => {},
      reviewUse: () => {},
      flagUse: () => {},
      undoReview: () => {},
      showUsers: () => {},
      showSessions: () => {},
      setUpSecondFactor: () => {},
      setFee: () => {},
      createDhmoPlan: () => {},
      setProviderNetwork: () => {},
      setIdleLock: () => {},
      showReferralSources: () => {},
      showLabs: () => {},
      showReferralProviders: () => {},
      setPracticePolicies: () => {},
      exportPractice: () => {},
      setOnlineBookingRule: () => {},
      showApiClients: () => {},
      showIntegrations: () => {},
      showWaitlist: () => {},
      showRecordBundle: () => {},
      showIntakeRequests: () => {},
      estimateOpen: () => false,
      showEstimate: () => {},
      printEstimate: () => {},
      correctAnnualMax: () => {},
      goodFaithOpen: () => false,
      goodFaithActions: () => [],
      goodFaithGiven: () => false,
      giveGoodFaith: () => {},
      printGoodFaith: () => {},
    });
    assert.ok(base.shell);

    shell.setAltHeld(true);
    assert.equal(shell.altHeld(), false);
    assert.deepEqual(changes, []);

    shell.open();
    shell.setAltHeld(true);
    assert.equal(shell.altHeld(), true);
    assert.deepEqual(changes, [true]);

    shell.setAltHeld(false);
    assert.equal(shell.altHeld(), false);
    assert.deepEqual(changes, [true, false]);

    shell.setAltHeld(true);
    assert.equal(shell.altHeld(), true);
    shell.close();
    assert.equal(shell.altHeld(), false);
    assert.deepEqual(changes, [true, false, true, false]);

    shell.open();
    shell.setAltHeld(true);
    shell.press('t');
    assert.deepEqual(ran, ['open_day']);
    assert.equal(overlay.type, 'closed');
    assert.equal(shell.altHeld(), false);
  });

  it('enforces alt permission independently and confirms alt actions through shell.confirm', () => {
    const denied = harness(
      { permissions: ['patient.view'], screen: 'schedule', holders: { 'patient.edit': ['Front desk'] } },
      [],
      {},
      null,
      NO_ONE,
    );
    denied.shell.open();
    denied.shell.press('p');
    denied.shell.setAltHeld(true);
    denied.shell.press('d');
    assert.deepEqual(denied.shellRan, []);
    const afterDenied = denied.overlay();
    assert.equal(afterDenied.type, 'menu');
    if (afterDenied.type === 'menu') {
      assert.equal(afterDenied.denied, 'patient.edit');
    }

    const allowed = harness(
      { permissions: ['patient.view', 'patient.edit'], screen: 'schedule' },
      [],
      {},
      null,
      NO_ONE,
    );
    allowed.shell.open();
    allowed.shell.press('p');
    allowed.shell.choose('patient.details', true);
    assert.deepEqual(allowed.shellRan, ['update_person_details']);

    let overlay: Overlay = { type: 'closed' };
    const ran: string[] = [];
    const confirmRegistry = {
      post: {
        key: 'p',
        glyph: 'check',
        label: 'Preview',
        run: 'preview_action',
        alt: { label: 'Post permanently', run: 'post_action', confirm: 'Post this record permanently?' },
      },
    };
    const shell = createMenuShell({
      read: () => overlay,
      write: (next) => {
        overlay = next;
      },
      registry: () => confirmRegistry,
      contribution: () => ({
        run: {
          preview_action: { fn: () => ran.push('preview_action') },
          post_action: { fn: () => ran.push('post_action'), posts: true },
        },
        ctx: () => ({ permissions: [], screen: 'schedule' }),
      }),
      people: { provider: () => [], found: () => null },
      signOut: () => {},
      officeId: () => null,
      current: () => null,
      setCurrent: () => {},
      privacy: () => false,
      togglePrivacy: () => {},
      registerPatient: () => {},
      addInsurance: () => {},
      verifyCoverage: () => {},
      recordPredetermination: () => {},
      requestPredetermination: () => {},
      bookEmergencyVisit: () => {},
      emergencyTypes: () => null,
      showPatientCard: () => {},
      updatePersonDetails: () => {},
      setProviderOfRecord: () => {},
      setTreatmentFollowUpOwner: () => {},
      setRecallPlan: () => {},
      setPatientReferral: () => {},
      setOutreachStop: () => {},
      manageCommunication: () => {},
      recordFollowUpCall: () => {},
      manageForms: () => {},
      mergePatient: () => {},
      ledgerOpen: () => false,
      ledgerRowActions: () => [],
      ledgerPlanActions: () => null,
      ledgerApplicableCredit: () => null,
      showLedger: () => {},
      manageMembership: () => {},
      postLedgerCharges: () => {},
      takeLedgerPayment: () => {},
      setUpLedgerPaymentPlan: () => {},
      endLedgerPaymentPlan: () => {},
      refundLedger: () => {},
      unapplyLedger: () => {},
      applyLedgerCredit: () => {},
      waiveLedgerFee: () => {},
      reverseLedgerRow: () => {},
      printStatement: () => {},
      printFamilyStatement: () => {},
      daySheetOpen: () => false,
      showDaySheet: () => {},
      printDaySheet: () => {},
      chooseDaySheetDay: () => {},
      reportOpen: () => false,
      reportRowActions: () => [],
      reportDrilled: () => false,
      reportFilterable: () => false,
      showReports: () => {},
      showWorklists: () => {},
      chooseReportPeriod: () => {},
      chooseReportFilter: () => {},
      drillReportRow: () => {},
      reportBack: () => {},
      openReportPatient: () => {},
      printReport: () => {},
      exportReport: () => {},
      depositFunds: () => {},
      closeBooks: () => {},
      reopenBooks: () => {},
      showCloseHistory: () => {},
      showMonthClose: () => {},
      importRemittance: () => {},
      claimsOpen: () => false,
      claimActions: () => [],
      claimFixable: () => false,
      claimRecoupable: () => false,
      showClaims: () => {},
      newClaim: () => {},
      attachClaim: () => {},
      submitClaim: () => {},
      postClaimEob: () => {},
      recoupClaim: () => {},
      unpostClaim: () => {},
      closeClaim: () => {},
      refuseClaim: () => {},
      discardClaim: () => {},
      replaceClaim: () => {},
      fixClaim: () => {},
      reviewsOpen: () => false,
      reviewActions: () => [],
      reviewUndoable: () => false,
      reviewCounts: () => NO_REVIEWS,
      showReviews: () => {},
      reviewUse: () => {},
      flagUse: () => {},
      undoReview: () => {},
      showUsers: () => {},
      showSessions: () => {},
      setUpSecondFactor: () => {},
      setFee: () => {},
      createDhmoPlan: () => {},
      setProviderNetwork: () => {},
      setIdleLock: () => {},
      showReferralSources: () => {},
      showLabs: () => {},
      showReferralProviders: () => {},
      setPracticePolicies: () => {},
      exportPractice: () => {},
      setOnlineBookingRule: () => {},
      showApiClients: () => {},
      showIntegrations: () => {},
      showWaitlist: () => {},
      showRecordBundle: () => {},
      showIntakeRequests: () => {},
      estimateOpen: () => false,
      showEstimate: () => {},
      printEstimate: () => {},
      correctAnnualMax: () => {},
      goodFaithOpen: () => false,
      goodFaithActions: () => [],
      goodFaithGiven: () => false,
      giveGoodFaith: () => {},
      printGoodFaith: () => {},
    });

    shell.open();
    shell.press('p', true);
    assert.deepEqual(ran, []);
    assert.equal(overlay.type, 'menu');
    if (overlay.type === 'menu') {
      assert.equal(overlay.confirmId, 'post');
      assert.equal(overlay.confirmAlt, true);
    }
    shell.setAltHeld(false);
    shell.confirm();
    assert.deepEqual(ran, ['post_action']);
    assert.equal(overlay.type, 'closed');
  });
});
