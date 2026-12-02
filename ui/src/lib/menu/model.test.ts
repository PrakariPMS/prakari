import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import {
  BREAK_GLASS_ROW_ID,
  BREAK_GLASS_RUN,
  CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE,
  activateRow,
  breakGlassOffered,
  deniedMessage,
  enterHasRow,
  filter,
  filterKeybindings,
  followSummon,
  keybindings,
  kindOf,
  lint,
  menuKeyForEvent,
  menuScreen,
  mergePracticeOverlay,
  offered,
  offeredRows,
  openRoot,
  permissionsForPatient,
  pressKeys,
  pressMenu,
  providerRowIds,
  providerRows,
  pushInput,
  pushSelect,
  pushTyped,
  reasonChoices,
  rows,
  spanLabel,
  stepVisit,
  summon,
  supplyProviderRows,
} from './model.ts';
import type { CurrentPatient, Entry, Handlers, KeysOverlay, LintError, MenuContext, MenuOverlay, Overlay, Provider, Registry, SummonResult } from './model.ts';
import { attachMenu, menu as commandMenu } from './controller.ts';
import { providerFailureRows } from './provider.ts';
import { handlersFor, registry as fullRegistry, scheduleHotkeys, scheduleRegistry, scheduleRootTitle, scheduleRun } from './registry.ts';
import { ROLE_TEMPLATE_PERMISSIONS } from './roleTemplates.ts';
import { createMenuShell, lintHandlers, shellRun } from './shell.ts';

const dmitri: CurrentPatient = {
  patientId: 'dmitri',
  chartId: 'chart',
  name: 'Dmitri Kowalczyk',
  chartNumber: '1001',
  nextVisit: null,
};

const noop = () => {};

function entry(key: string, label: string, over: Partial<Entry> = {}): Entry {
  return { key, glyph: key, label, ...over };
}

function handlers(): Handlers {
  return {
    run: {
      open_chart: { fn: noop },
      reschedule_appointment: { fn: noop },
      complete_procedure: { fn: noop, posts: true },
    },
    when: {
      'selection:appointment': () => true,
      never: () => false,
    },
    checked: {
      'view:operatory': () => true,
      'view:provider': () => false,
    },
    provider: {
      patients: () => [],
    },
  };
}

function context(
  permissions: readonly string[] = [],
  holders: Readonly<Record<string, readonly string[]>> = {},
  over: Partial<MenuContext> = {},
): MenuContext {
  return { permissions, holders, screen: 'schedule', ...over };
}

function codes(errors: LintError[]): string[] {
  return errors.map((error) => error.code);
}

const filterRegistry: Registry = Object.fromEntries(
  Object.entries(scheduleRegistry).filter(([id]) => id !== 'dayend' && !id.startsWith('dayend.')),
);

describe('kind', () => {
  it('treats an entry with run as an action', () => {
    assert.equal(kindOf(entry('m', 'Reschedule', { run: 'reschedule_appointment' })), 'action');
  });

  it('treats an entry with target as a link', () => {
    assert.equal(kindOf(entry('g', 'Chart', { target: 'chart' })), 'link');
  });

  it('treats an entry with neither run nor target as a submenu', () => {
    assert.equal(kindOf(entry('a', 'Appointment')), 'submenu');
    assert.equal(kindOf(entry('p', 'Patients', { provider: 'patients' })), 'submenu');
  });

  it('treats run as an action even when target is also set', () => {
    assert.equal(kindOf(entry('g', 'Chart', { run: 'open_chart', target: 'chart' })), 'action');
  });
});

describe('rows', () => {
  it('hides a row when its check fails and shows it when the check passes', () => {
    const registry: Registry = {
      seat: entry('s', 'Seat', { when: 'selection:appointment', run: 'reschedule_appointment' }),
      secret: entry('x', 'Secret', { when: 'never', run: 'open_chart' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['seat', 'chart'],
    );
  });

  it('hides a row whose when name is not registered', () => {
    const registry: Registry = {
      seat: entry('s', 'Seat', { when: 'missing', run: 'reschedule_appointment' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['chart'],
    );
  });

  it('dims a row when the permission is missing and attaches that permission', () => {
    const registry: Registry = {
      adjust: entry('a', 'Adjust', { permission: 'money.adjust', run: 'open_chart' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
      booked: entry('b', 'Book', { permission: 'schedule.book', run: 'reschedule_appointment' }),
    };
    const listed = rows(registry, '', context(['schedule.book']), handlers());
    const adjust = listed.find((row) => row.id === 'adjust');
    const chart = listed.find((row) => row.id === 'chart');
    const booked = listed.find((row) => row.id === 'booked');
    assert.equal(adjust?.dimmed, true);
    assert.equal(adjust?.permission, 'money.adjust');
    assert.equal(chart?.dimmed, false);
    assert.equal(chart?.permission, undefined);
    assert.equal(booked?.dimmed, false);
    assert.equal(booked?.permission, undefined);
  });

  it('dims a row without changing its check', () => {
    const registry: Registry = {
      view: entry('v', 'View'),
      'view.privacy': entry('p', 'Privacy', {
        checked: 'view:operatory',
        permission: 'schedule.view',
        run: 'open_chart',
      }),
    };
    const [privacy] = rows(registry, 'view', context(), handlers());
    assert.equal(privacy?.dimmed, true);
    assert.equal(privacy?.permission, 'schedule.view');
    assert.equal(privacy?.checked, true);
  });

  it('leaves checked false when the check fails or the name is not registered', () => {
    const registry: Registry = {
      view: entry('v', 'View'),
      'view.provider': entry('p', 'Provider', { checked: 'view:provider', run: 'open_chart' }),
      'view.missing': entry('m', 'Missing', { checked: 'missing', run: 'open_chart' }),
      'view.plain': entry('x', 'Plain', { run: 'open_chart' }),
    };
    const listed = rows(registry, 'view', context(), handlers());
    assert.deepEqual(
      listed.map((row) => [row.id, row.checked]),
      [
        ['view.provider', false],
        ['view.missing', false],
        ['view.plain', false],
      ],
    );
  });

  it('marks a row checked when its check passes', () => {
    const registry: Registry = {
      view: entry('v', 'View'),
      'view.operatory': entry('o', 'Operatory', { checked: 'view:operatory', run: 'open_chart' }),
    };
    const [operatory] = rows(registry, 'view', context(), handlers());
    assert.equal(operatory?.checked, true);
  });

  it('hides an empty submenu and keeps its siblings', () => {
    const registry: Registry = {
      empty: entry('e', 'Empty'),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['chart'],
    );
  });

  it('hides a submenu whose rows are all hidden', () => {
    const registry: Registry = {
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { when: 'never', run: 'reschedule_appointment' }),
      'appointment.cancel': entry('x', 'Cancel', { when: 'never', run: 'open_chart' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['chart'],
    );
    assert.deepEqual(rows(registry, 'appointment', context(), handlers()), []);
  });

  it('hides a submenu when its only nested row is hidden', () => {
    const registry: Registry = {
      outer: entry('o', 'Outer'),
      'outer.inner': entry('i', 'Inner'),
      'outer.inner.leaf': entry('l', 'Leaf', { when: 'never', run: 'open_chart' }),
      keep: entry('k', 'Keep', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['keep'],
    );
  });

  it('keeps a submenu that still has a visible row', () => {
    const registry: Registry = {
      appointment: entry('a', 'Appointment', { when: 'selection:appointment' }),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
      'appointment.secret': entry('x', 'Secret', { when: 'never', run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['appointment'],
    );
    assert.deepEqual(
      rows(registry, 'appointment', context(), handlers()).map((row) => row.id),
      ['appointment.seat'],
    );
  });

  it('keeps a provider submenu that has no static children', () => {
    const registry: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
      empty: entry('e', 'Empty'),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['patients'],
    );
  });

  it('keeps a provider submenu when its static rows are all hidden', () => {
    const registry: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
      'patients.old': entry('o', 'Old', { when: 'never', run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['patients'],
    );
    assert.deepEqual(rows(registry, 'patients', context(), handlers()), []);
  });

  it('keeps registry order', () => {
    const registry: Registry = {
      n: entry('n', 'Next', { run: 'open_chart' }),
      z: entry('z', 'Zoom', { run: 'open_chart' }),
      a: entry('a', 'Again', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['n', 'z', 'a'],
    );
  });

  it('lists only the direct children of a menu', () => {
    const registry: Registry = {
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
      'appointment.seat.now': entry('n', 'Now', { run: 'open_chart' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(
      rows(registry, '', context(), handlers()).map((row) => row.id),
      ['appointment', 'chart'],
    );
    assert.deepEqual(
      rows(registry, 'appointment', context(), handlers()).map((row) => row.id),
      ['appointment.seat'],
    );
  });

  it('uses the label as the title when the entry has none', () => {
    const registry: Registry = {
      chart: entry('c', 'Chart', { run: 'open_chart' }),
      goto: entry('g', 'Go to', { title: 'Go to a day', run: 'open_chart' }),
    };
    const listed = rows(registry, '', context(), handlers());
    assert.equal(listed[0]?.title, 'Chart');
    assert.equal(listed[1]?.title, 'Go to a day');
  });

  it('does not call run or provider handlers', () => {
    let runs = 0;
    let provided = 0;
    const registered = handlers();
    registered.run.open_chart = {
      fn: () => {
        runs += 1;
      },
    };
    registered.provider.patients = () => {
      provided += 1;
      return [];
    };
    const registry: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    rows(registry, '', context(), registered);
    filter(registry, '', 'chart', context(), registered);
    summon(registry, 'chart', context(), registered);
    assert.equal(runs, 0);
    assert.equal(provided, 0);
  });
});

describe('filter', () => {
  const registry: Registry = {
    appointment: entry('a', 'Appointment', { title: 'Visit day' }),
    'appointment.reschedule': entry('m', 'Move', {
      description: 'Move this visit',
      run: 'reschedule_appointment',
    }),
    'appointment.seat': entry('s', 'Seat visit', {
      description: 'A visit today',
      run: 'reschedule_appointment',
    }),
    adjust: entry('j', 'Adjust account', {
      description: 'Post an adjustment',
      permission: 'money.adjust',
      run: 'open_chart',
    }),
    secret: entry('x', 'Secret adjust', { when: 'never', run: 'open_chart' }),
    empty: entry('e', 'Empty seat'),
  };

  it('matches the label, the last id segment and the description with ranges', () => {
    const visit = filter(registry, '', 'visit', context(), handlers());
    const seat = visit.find((hit) => hit.id === 'appointment.seat');
    const moved = visit.find((hit) => hit.id === 'appointment.reschedule');
    assert.deepEqual(seat?.matches, [
      { field: 'label', start: 5, end: 10 },
      { field: 'description', start: 2, end: 7 },
    ]);
    assert.deepEqual(moved?.matches, [{ field: 'description', start: 10, end: 15 }]);

    const schedule = filter(registry, '', 'schedule', context(), handlers());
    assert.deepEqual(
      schedule.map((hit) => hit.id),
      ['appointment.reschedule'],
    );
    assert.deepEqual(schedule[0]?.matches, [{ field: 'segment', start: 2, end: 10 }]);
  });

  it('does not match an earlier id segment, the title, the glyph or the key', () => {
    const earlier = filter(registry, '', 'appointment', context(), handlers());
    assert.deepEqual(
      earlier.map((hit) => hit.id),
      ['appointment'],
    );
    assert.deepEqual(earlier[0]?.matches, [
      { field: 'label', start: 0, end: 11 },
      { field: 'segment', start: 0, end: 11 },
    ]);

    const only = {
      'alpha.beta': entry('q', 'Label', {
        glyph: 'glyph-zz',
        title: 'Titlezz',
        description: 'About',
        run: 'open_chart',
      }),
      alpha: entry('a', 'Alpha'),
    };
    assert.deepEqual(filter(only, '', 'glyph-zz', context(), handlers()), []);
    assert.deepEqual(filter(only, '', 'Titlezz', context(), handlers()), []);
    assert.deepEqual(filter(only, '', 'q', context(), handlers()), []);
    assert.deepEqual(
      filter(only, '', 'beta', context(), handlers()).map((hit) => hit.id),
      ['alpha.beta'],
    );
  });

  it('matches without regard to case and keeps ranges in the original text', () => {
    const hits = filter(registry, '', 'ReScHeDu', context(), handlers());
    assert.deepEqual(
      hits.map((hit) => hit.id),
      ['appointment.reschedule'],
    );
    assert.deepEqual(hits[0]?.matches, [{ field: 'segment', start: 0, end: 8 }]);
    assert.equal('reschedule'.slice(0, 8), 'reschedu');
  });

  it('reports every non-overlapping match in a field', () => {
    const papaya: Registry = {
      snack: entry('s', 'papaya', { run: 'open_chart' }),
    };
    const hits = filter(papaya, '', 'pa', context(), handlers());
    assert.deepEqual(hits[0]?.matches, [
      { field: 'label', start: 0, end: 2 },
      { field: 'label', start: 2, end: 4 },
    ]);
  });

  it('includes a dimmed row and excludes a hidden row', () => {
    const hits = filter(registry, '', 'adjust', context(), handlers());
    assert.deepEqual(
      hits.map((hit) => hit.id),
      ['adjust'],
    );
    assert.equal(hits[0]?.dimmed, true);
    assert.equal(hits[0]?.permission, 'money.adjust');
  });

  it('excludes a hidden submenu from search even when its label matches', () => {
    const hits = filter(registry, '', 'seat', context(), handlers());
    assert.deepEqual(
      hits.map((hit) => hit.id),
      ['appointment.seat'],
    );
  });

  it('adds the ancestor labels for a row deeper than one level', () => {
    const fromRoot = filter(registry, '', 'Move this', context(), handlers());
    assert.equal(fromRoot[0]?.id, 'appointment.reschedule');
    assert.deepEqual(fromRoot[0]?.path, ['Appointment']);

    const fromAppointment = filter(registry, 'appointment', 'visit', context(), handlers());
    const seat = fromAppointment.find((hit) => hit.id === 'appointment.seat');
    assert.deepEqual(seat?.path, []);
    assert.deepEqual(
      fromAppointment.map((hit) => hit.id),
      ['appointment.seat', 'appointment.reschedule'],
    );
    assert.ok(fromAppointment.every((hit) => hit.id !== 'appointment'));
    assert.ok(fromAppointment.every((hit) => hit.id !== 'adjust'));
  });

  it('uses ancestor labels, not titles, on the path', () => {
    const deep: Registry = {
      chart: entry('c', 'Chart', { title: 'Patient chart' }),
      'chart.plan': entry('p', 'Plan', { title: 'Plan treatment' }),
      'chart.plan.resin': entry('r', 'Resin', { description: 'filling', run: 'open_chart' }),
    };
    const fromRoot = filter(deep, '', 'filling', context(), handlers());
    assert.deepEqual(fromRoot[0]?.path, ['Chart', 'Plan']);
    const fromChart = filter(deep, 'chart', 'filling', context(), handlers());
    assert.deepEqual(fromChart[0]?.path, ['Plan']);
  });

  it('ranks immediate children before deeper descendants, breaking ties by kind and registry order', () => {
    const ordered: Registry = {
      'b.child': entry('c', 'Beta child item', { run: 'open_chart' }),
      b: entry('b', 'Beta item'),
      a: entry('a', 'Alpha item', { run: 'open_chart' }),
    };
    assert.deepEqual(
      filter(ordered, '', 'item', context(), handlers()).map((hit) => hit.id),
      ['a', 'b', 'b.child'],
    );
  });

  it('requires whole words for description matches and rejects mid-word substrings', () => {
    const descRegistry: Registry = {
      review: entry('r', 'Review', { description: 'Approve request', run: 'open_chart' }),
      repeat: entry('p', 'Repeat', { description: 'Reapprove then approve', run: 'open_chart' }),
      coffee: entry('c', 'Coffee', { description: 'Review café menu', run: 'open_chart' }),
      remit: entry('m', 'Remittance', { description: 'Post EOB/ERA payment', run: 'open_chart' }),
    };
    assert.deepEqual(filter(descRegistry, '', 'pro', context(), handlers()), []);
    assert.deepEqual(filter(descRegistry, '', 'app', context(), handlers()), []);
    assert.deepEqual(filter(descRegistry, '', 'ove', context(), handlers()), []);
    assert.deepEqual(filter(descRegistry, '', 'caf', context(), handlers()), []);

    const approved = filter(descRegistry, '', 'approve', context(), handlers());
    assert.deepEqual(
      approved.map((hit) => hit.id),
      ['review', 'repeat'],
    );
    assert.deepEqual(approved[0]?.matches, [{ field: 'description', start: 0, end: 7 }]);
    assert.deepEqual(approved[1]?.matches, [{ field: 'description', start: 15, end: 22 }]);

    assert.deepEqual(
      filter(descRegistry, '', 'café', context(), handlers()).map((hit) => hit.id),
      ['coffee'],
    );
    assert.deepEqual(
      filter(descRegistry, '', 'eob', context(), handlers()).map((hit) => hit.id),
      ['remit'],
    );
    assert.deepEqual(
      filter(descRegistry, '', 'era', context(), handlers()).map((hit) => hit.id),
      ['remit'],
    );
  });

  it('requires every whitespace-separated token to match across label, segment, aliases and whole-word description', () => {
    const multi: Registry = {
      recall: entry('r', 'Recall list', {
        aliases: ['recare', 'short notice'],
        description: 'Approve continuing hygiene',
        run: 'open_chart',
      }),
      other: entry('o', 'Other', {
        aliases: ['recare'],
        description: 'Unrelated item',
        run: 'open_chart',
      }),
    };
    assert.deepEqual(filter(multi, '', '   ', context(), handlers()), []);
    assert.deepEqual(
      filter(multi, '', '  recare   list  ', context(), handlers()).map((hit) => hit.id),
      ['recall'],
    );
    assert.deepEqual(
      filter(multi, '', 'recare approve', context(), handlers()).map((hit) => hit.id),
      ['recall'],
    );
    assert.deepEqual(
      filter(multi, '', 'short notice', context(), handlers()).map((hit) => hit.id),
      ['recall'],
    );
    assert.deepEqual(filter(multi, '', 'recare pro', context(), handlers()), []);
    assert.deepEqual(filter(multi, '', 'recare missing', context(), handlers()), []);

    const screen = menuScreen(
      multi,
      { type: 'menu', stack: [{ menuId: '', filter: 'recare list', index: 0 }], confirmId: null, denied: null },
      context(),
      handlers(),
      'Schedule',
    );
    assert.deepEqual(screen.rows[0]?.pieces, [
      { text: 'Recall ', match: false },
      { text: 'list', match: true },
    ]);

    const aliasOnlyScreen = menuScreen(
      multi,
      { type: 'menu', stack: [{ menuId: '', filter: 'short notice', index: 0 }], confirmId: null, denied: null },
      context(),
      handlers(),
      'Schedule',
    );
    assert.deepEqual(aliasOnlyScreen.rows[0]?.pieces, [{ text: 'Recall list', match: false }]);
  });

  it('ranks immediate children before deeper descendants regardless of match tier', () => {
    const scoped: Registry = {
      group: entry('g', 'Group'),
      'group.exact': entry('e', 'Walkout', { run: 'open_chart' }),
      'group.alias': entry('a', 'Bill', { aliases: ['walkout'], run: 'open_chart' }),
      directDesc: entry('d', 'Direct', { description: 'Finish walkout today', run: 'open_chart' }),
    };
    assert.deepEqual(
      filter(scoped, '', 'walkout', context(), handlers()).map((hit) => hit.id),
      ['directDesc', 'group.exact', 'group.alias'],
    );
  });

  it('ranks exact label > label prefix > exact alias > alias prefix > substring > mixed description > description-only', () => {
    const tiered: Registry = {
      descOnly: entry('a', 'Zebra', { description: 'Post claim today', run: 'open_chart' }),
      substring: entry('c', 'View claim status', { run: 'open_chart' }),
      aliasPrefix: entry('d', 'Insurance', { aliases: ['claims center'], run: 'open_chart' }),
      exactAlias: entry('e', 'Billing', { aliases: ['claim'], run: 'open_chart' }),
      labelPrefix: entry('f', 'Claim queue', { run: 'open_chart' }),
      exactLabel: entry('g', 'Claim', { run: 'open_chart' }),
    };
    assert.deepEqual(
      filter(tiered, '', 'claim', context(), handlers()).map((hit) => hit.id),
      ['exactLabel', 'labelPrefix', 'exactAlias', 'aliasPrefix', 'substring', 'descOnly'],
    );

    const multiTier: Registry = {
      descOnly: entry('a', 'Other', { description: 'Post claim today', run: 'open_chart' }),
      mixedDesc: entry('b', 'Post bill', { description: 'Handle claim now', run: 'open_chart' }),
      allPrimary: entry('c', 'Post', { aliases: ['claim'], run: 'open_chart' }),
      exactLabel: entry('d', 'Post claim', { run: 'open_chart' }),
    };
    assert.deepEqual(
      filter(multiTier, '', 'post claim', context(), handlers()).map((hit) => hit.id),
      ['exactLabel', 'allPrimary', 'mixedDesc', 'descOnly'],
    );
  });

  it('breaks equal-tier ties deterministically by depth, action before link before submenu, and original registry order', () => {
    const tied: Registry = {
      outer: entry('o', 'Outer'),
      'outer.sub': entry('s', 'Sub'),
      'outer.sub.deep_action': entry('d', 'Alpha deep', { run: 'open_chart' }),
      'outer.folder': entry('f', 'Alpha folder'),
      'outer.folder.leaf': entry('l', 'Leaf', { run: 'open_chart' }),
      'outer.shortcut': entry('k', 'Alpha link', { target: 'outer.second_action' }),
      'outer.first_action': entry('a', 'Alpha one', { run: 'open_chart' }),
      'outer.second_action': entry('b', 'Alpha two', { run: 'open_chart' }),
    };
    assert.deepEqual(
      filter(tied, '', 'alpha', context(), handlers()).map((hit) => hit.id),
      [
        'outer.first_action',
        'outer.second_action',
        'outer.shortcut',
        'outer.folder',
        'outer.sub.deep_action',
      ],
    );
  });

  it('surfaces dental terminology synonyms on schedule and chart registries', () => {
    const scheduleCtx: MenuContext = {
      permissions: ['schedule.view', 'schedule.book', 'schedule.flow', 'money.view_ledger', 'money.charge', 'claim.view', 'claim.adjudicate', 'claim.post_payment', 'chart.view', 'patient.edit', 'patient.view'],
      screen: 'schedule',
      current: dmitri,
      selection: 'visit-1',
      allowedActions: ['arrive', 'seat', 'check_out', 'reschedule', 'cancel', 'no_show'],
      visitTyped: true,
    };
    const allHandlers = lintHandlers();
    const ids = (query: string, ctx: MenuContext = scheduleCtx) =>
      filter(fullRegistry, '', query, ctx, allHandlers).map((hit) => hit.id);

    assert.equal(ids('recare', { ...scheduleCtx, current: null, selection: null })[0], 'goto.recall');
    assert.equal(ids('prophy', { ...scheduleCtx, current: null, selection: null })[0], 'goto.recall');
    assert.equal(ids('cleaning', { ...scheduleCtx, current: null, selection: null })[0], 'goto.recall');
    assert.equal(ids('hygiene', { ...scheduleCtx, current: null, selection: null })[0], 'goto.recall');
    assert.ok(ids('recare').includes('patient.recall_plan'));
    assert.ok(ids('recare').includes('appointment.book_next_recall'));
    assert.equal(ids('recare list')[0], 'goto.recall');

    assert.ok(ids('eob').includes('patient.claims'));
    assert.ok(ids('eob').includes('goto.import'));
    assert.equal(ids('835')[0], 'goto.import');
    assert.ok(ids('era').includes('patient.claims'));
    assert.ok(ids('era').includes('goto.import'));
    assert.equal(ids('eob', { ...scheduleCtx, claimsOpen: true, claimActions: ['post_eob'] })[0], 'claims');
    assert.ok(ids('eob', { ...scheduleCtx, claimsOpen: true, claimActions: ['post_eob'] }).includes('claims.eob'));

    assert.ok(ids('walkout').includes('patient.ledger'));
    assert.ok(ids('walkout').includes('appointment.check_out'));
    assert.ok(ids('superbill').includes('patient.ledger'));
    assert.equal(ids('walkout', { ...scheduleCtx, ledgerOpen: true })[0], 'ledger');
    assert.ok(ids('walkout', { ...scheduleCtx, ledgerOpen: true }).includes('ledger.statement'));

    assert.ok(ids('asap').includes('goto.waitlist'));
    assert.ok(ids('asap').includes('goto.unscheduled'));
    assert.ok(ids('short notice').includes('goto.waitlist'));
    assert.ok(ids('cancellation list').includes('goto.waitlist'));

    assert.ok(ids('tx').includes('patient.book_plan'));
    assert.ok(ids('tx').includes('patient.estimate'));

    const chartCtx: MenuContext = {
      permissions: ['chart.view', 'chart.record', 'note.write', 'note.sign', 'plan.write', 'schedule.view'],
      screen: 'chart',
      current: dmitri,
      hasPerioExam: true,
    };
    const chartIds = ids('srp', chartCtx);
    assert.equal(chartIds[0], 'view.srp_recommendations');
    assert.ok(chartIds.includes('record.plan.scaling'));
    assert.ok(ids('tx', chartCtx).includes('record.plan'));
    assert.ok(ids('rct', chartCtx).includes('record.plan.root_canal'));
    assert.ok(ids('rx', chartCtx).includes('record.prescription'));
    assert.ok(ids('xray', chartCtx).includes('record.image'));
    assert.ok(ids('cavity', chartCtx).includes('record.condition.caries'));

    const perioCtx: MenuContext = { ...chartCtx, screen: 'perio' };
    assert.ok(ids('probing', perioCtx).includes('view.exam'));
    assert.ok(ids('gum', perioCtx).includes('view.exam'));
  });

  it('returns nothing for an empty query', () => {
    assert.deepEqual(filter(registry, '', '', context(), handlers()), []);
  });

  it('hides descendants of a menu whose own check fails', () => {
    const guarded: Registry = {
      appointment: entry('a', 'Appointment', { when: 'never' }),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
    };
    assert.deepEqual(filter(guarded, '', 'seat', context(), handlers()), []);
    assert.deepEqual(rows(guarded, '', context(), handlers()), []);
  });
});

describe('summon', () => {
  const registry: Registry = {
    appointment: entry('a', 'Appointment'),
    'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
    chart: entry('c', 'Chart'),
    jump: entry('j', 'Jump', { target: 'chart' }),
    complete: entry('d', 'Complete', { run: 'complete_procedure', confirm: true, permission: 'chart.edit' }),
    plain: entry('p', 'Plain', { run: 'open_chart', permission: 'schedule.book' }),
    guarded: entry('g', 'Guarded', { run: 'open_chart', when: 'never', permission: 'schedule.book' }),
    linked: entry('l', 'Linked', { target: 'chart', when: 'never', permission: 'schedule.book' }),
    closed: entry('k', 'Closed', { when: 'never' }),
    missingWhen: entry('w', 'Missing when', { when: 'missing', run: 'open_chart' }),
  };

  it('opens a submenu that still has a visible row and refuses one rows would hide', () => {
    const empty: Registry = { spare: entry('e', 'Spare') };
    assert.deepEqual(rows(empty, '', context(), handlers()), []);
    assert.deepEqual(summon(empty, 'spare', context(), handlers()), { type: 'unavailable' });
    assert.deepEqual(summon(registry, 'appointment', context(), handlers()), {
      type: 'open',
      menuId: 'appointment',
    });
    const provided: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
    };
    assert.deepEqual(rows(provided, 'patients', context(), handlers()), []);
    assert.deepEqual(summon(provided, 'patients', context(), handlers()), {
      type: 'open',
      menuId: 'patients',
    });
    const hidden: Registry = {
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { when: 'never', run: 'reschedule_appointment' }),
      'appointment.cancel': entry('x', 'Cancel', { when: 'never', run: 'open_chart' }),
    };
    assert.deepEqual(rows(hidden, '', context(), handlers()), []);
    assert.deepEqual(summon(hidden, 'appointment', context(), handlers()), { type: 'unavailable' });
  });

  it('opens a link target', () => {
    assert.deepEqual(summon(registry, 'jump', context(), handlers()), {
      type: 'open',
      target: 'chart',
    });
  });

  it('asks to confirm an action that has confirm', () => {
    assert.deepEqual(summon(registry, 'complete', context(['chart.edit']), handlers()), {
      type: 'confirm',
      id: 'complete',
    });
  });

  it('runs an action that has no confirm', () => {
    assert.deepEqual(summon(registry, 'plain', context(['schedule.book']), handlers()), {
      type: 'run',
      name: 'open_chart',
    });
    assert.deepEqual(summon(registry, 'appointment.seat', context(), handlers()), {
      type: 'run',
      name: 'reschedule_appointment',
    });
  });

  it('denies a row when the user lacks its permission', () => {
    assert.deepEqual(summon(registry, 'plain', context(), handlers()), {
      type: 'denied',
      permission: 'schedule.book',
    });
    assert.deepEqual(summon(registry, 'complete', context(), handlers()), {
      type: 'denied',
      permission: 'chart.edit',
    });
    const link: Registry = {
      chart: entry('c', 'Chart'),
      jump: entry('j', 'Jump', { target: 'chart', permission: 'chart.view' }),
    };
    assert.deepEqual(summon(link, 'jump', context(), handlers()), {
      type: 'denied',
      permission: 'chart.view',
    });
  });

  it('reports unavailable when the when check fails', () => {
    assert.deepEqual(summon(registry, 'guarded', context(['schedule.book']), handlers()), {
      type: 'unavailable',
    });
    assert.deepEqual(summon(registry, 'linked', context(['schedule.book']), handlers()), {
      type: 'unavailable',
    });
    assert.deepEqual(summon(registry, 'closed', context(), handlers()), { type: 'unavailable' });
  });

  it('reports unavailable when the when name is not registered', () => {
    assert.deepEqual(summon(registry, 'missingWhen', context(), handlers()), { type: 'unavailable' });
  });

  it('does not run the handler when the permission is missing', () => {
    let runs = 0;
    const registered = handlers();
    registered.run.open_chart = {
      fn: () => {
        runs += 1;
      },
    };
    const registry: Registry = {
      adjust: entry('a', 'Adjust', { permission: 'money.adjust', run: 'open_chart' }),
    };
    const ctx = context([], { 'money.adjust': ['Billing', 'Office Manager'] });
    assert.deepEqual(summon(registry, 'adjust', ctx, registered), {
      type: 'denied',
      permission: 'money.adjust',
    });
    const fromHash = followSummon(registry, 'adjust', ctx, registered);
    const pressed = pressMenu(openRoot(), 'a', registry, ctx, registered);
    const clicked = activateRow(openRoot(), 'adjust', registry, ctx, registered);
    assert.equal(fromHash.run, null);
    assert.equal(pressed?.run, null);
    assert.equal(clicked.run, null);
    assert.equal(runs, 0);
    for (const action of [fromHash, pressed, clicked]) {
      if (action === null || action.overlay.type !== 'menu') throw new Error('expected a menu');
      const screen = menuScreen(registry, action.overlay, ctx, registered, 'Schedule');
      assert.equal(screen.denied, deniedMessage('money.adjust', ['Billing', 'Office Manager']));
    }
  });

  it('reports unknown and warns for a route that is not registered', () => {
    const seen: unknown[][] = [];
    const original = console.warn;
    console.warn = (...args: unknown[]) => {
      seen.push(args);
    };
    try {
      assert.deepEqual(summon(registry, 'missing', context(), handlers()), { type: 'unknown' });
      assert.deepEqual(summon(registry, 'chart', context(), handlers()), { type: 'unavailable' });
      assert.equal(seen.length, 1);
      assert.equal(seen[0]?.[0], 'unknown menu route: missing');
    } finally {
      console.warn = original;
    }
  });
});

describe('lint', () => {
  it('rejects a key repeated within one menu and accepts the same key in another menu', () => {
    const bad: Registry = {
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
      'appointment.stand': entry('s', 'Stand', { run: 'open_chart' }),
      other: entry('s', 'Other', { run: 'open_chart' }),
    };
    const badErrors = lint(bad, handlers(), []);
    assert.deepEqual(codes(badErrors), ['duplicate-key']);
    assert.deepEqual(badErrors[0]?.ids, ['appointment.seat', 'appointment.stand']);

    const good: Registry = {
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
      'appointment.confirm': entry('c', 'Confirm', { run: 'open_chart' }),
      other: entry('s', 'Other', { run: 'open_chart' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('rejects a shared verb on the wrong letter and accepts the shared letters', () => {
    const bad: Registry = {
      find: entry('a', 'Find', { run: 'open_chart' }),
      goto: entry('b', 'Go to', { run: 'open_chart' }),
      view: entry('c', 'View', { run: 'open_chart' }),
      help: entry('d', 'Help', { run: 'open_chart' }),
      menu: entry('m', 'Menu'),
      'menu.find': entry('q', 'Find here', { run: 'open_chart' }),
    };
    assert.deepEqual(
      lint(bad, handlers(), []).map((error) => [error.code, error.id]),
      [
        ['verb-letter', 'find'],
        ['verb-letter', 'goto'],
        ['verb-letter', 'view'],
        ['verb-letter', 'help'],
        ['verb-letter', 'menu.find'],
      ],
    );

    const good: Registry = {
      opening: entry('o', 'Find opening'),
      'opening.short': entry('3', '30 min', { run: 'open_chart' }),
      appointment: entry('a', 'Appointment'),
      'appointment.checkout': entry('o', 'Check out', { run: 'open_chart' }),
      find: entry('f', 'Find', { run: 'open_chart' }),
      schedule: entry('s', 'Schedule'),
      'schedule.find': entry('f', 'Find', { run: 'open_chart' }),
      goto: entry('g', 'Go to', { run: 'open_chart' }),
      view: entry('v', 'View', { run: 'open_chart' }),
      help: entry('?', 'Help', { run: 'open_chart' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('rejects an unregistered run, when, checked or provider name', () => {
    const bad: Registry = {
      a: entry('a', 'A', { run: 'nope' }),
      b: entry('b', 'B', { when: 'nope' }),
      c: entry('c', 'C', { checked: 'nope', run: 'open_chart' }),
      d: entry('d', 'D', { provider: 'nope' }),
    };
    assert.deepEqual(
      lint(bad, handlers(), []).map((error) => [error.code, error.id, error.field]),
      [
        ['unregistered', 'a', 'run'],
        ['unregistered', 'b', 'when'],
        ['unregistered', 'c', 'checked'],
        ['unregistered', 'd', 'provider'],
      ],
    );

    const good: Registry = {
      a: entry('a', 'A', { run: 'open_chart', when: 'selection:appointment', checked: 'view:operatory' }),
      d: entry('d', 'D', { provider: 'patients' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('requires confirm on an action that posts', () => {
    const missing: Registry = {
      complete: entry('c', 'Complete', { run: 'complete_procedure' }),
    };
    assert.deepEqual(
      lint(missing, handlers(), []).map((error) => [error.code, error.id]),
      [['posts-without-confirm', 'complete']],
    );

    const explicit: Registry = {
      complete: entry('c', 'Complete', { run: 'complete_procedure', confirm: false }),
    };
    assert.deepEqual(codes(lint(explicit, handlers(), [])), ['posts-without-confirm']);

    const good: Registry = {
      complete: entry('d', 'Complete', { run: 'complete_procedure', confirm: true }),
      move: entry('m', 'Move', { run: 'reschedule_appointment' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('a chart record row without posts fails and a posting row without confirm still fails', () => {
    const chart: Registry = {
      missing: entry('m', 'Missing', { run: 'record_chart' }),
    };
    const bare = handlers();
    const unmarked: Handlers = { ...bare, run: { ...bare.run, record_chart: { fn: noop } } };
    assert.deepEqual(
      lint(chart, unmarked, []).map((error) => [error.code, error.id]),
      [['chart-row-not-posting', 'missing']],
    );
    assert.match(lint(chart, unmarked, [])[0]?.message ?? '', /chart rows confirm completions on the quick line/);

    const posted: Handlers = { ...bare, run: { ...bare.run, record_chart: { fn: noop, posts: true } } };
    assert.deepEqual(
      lint(chart, posted, []).map((error) => [error.code, error.id]),
      [['posts-without-confirm', 'missing']],
    );

    const exempt: Handlers = {
      ...bare,
      run: {
        ...bare.run,
        record_chart: { fn: noop, posts: true, confirmExemption: CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE },
      },
    };
    assert.deepEqual(lint(chart, exempt, []), []);

    const complete: Registry = {
      complete: entry('c', 'Complete', { run: 'complete_procedure' }),
    };
    const exemptedComplete: Handlers = {
      ...handlers(),
      run: {
        ...handlers().run,
        complete_procedure: {
          fn: noop,
          posts: true,
          confirmExemption: CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE,
        },
      },
    };
    assert.deepEqual(
      lint(complete, handlers(), []).map((error) => [error.code, error.id]),
      [['posts-without-confirm', 'complete']],
    );
    assert.deepEqual(
      lint(complete, exemptedComplete, []).map((error) => [error.code, error.id]),
      [['posts-without-confirm', 'complete']],
    );
  });

  it('rejects a hotkey route that does not resolve', () => {
    const registry: Registry = {
      find: entry('f', 'Find', { run: 'open_chart' }),
      appointment: entry('a', 'Appointment'),
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
    };
    assert.deepEqual(
      lint(registry, handlers(), ['appointment.seat', 'appointment.missing']).map((error) => [error.code, error.route]),
      [['unresolved-hotkey', 'appointment.missing']],
    );
    assert.deepEqual(lint(registry, handlers(), ['find', 'appointment.seat']), []);
  });

  it('rejects a dotted id whose parent entry is missing', () => {
    const bad: Registry = {
      'appointment.seat': entry('s', 'Seat', { run: 'reschedule_appointment' }),
    };
    assert.deepEqual(
      lint(bad, handlers(), []).map((error) => [error.code, error.id]),
      [['missing-parent', 'appointment.seat']],
    );

    const chain: Registry = {
      'a.b': entry('b', 'B'),
      'a.b.c': entry('c', 'C', { run: 'open_chart' }),
    };
    assert.deepEqual(
      lint(chain, handlers(), []).map((error) => [error.code, error.id]),
      [['missing-parent', 'a.b']],
    );

    const good: Registry = {
      a: entry('a', 'A'),
      'a.b': entry('b', 'B'),
      'a.b.c': entry('c', 'C', { run: 'open_chart' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('rejects a link whose target is missing', () => {
    const bad: Registry = {
      jump: entry('j', 'Jump', { target: 'chart' }),
    };
    assert.deepEqual(
      lint(bad, handlers(), []).map((error) => [error.code, error.id]),
      [['missing-target', 'jump']],
    );

    const good: Registry = {
      chart: entry('c', 'Chart'),
      jump: entry('j', 'Jump', { target: 'chart' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });

  it('rejects an entry that sets more than one of run, target and provider', () => {
    const chart: Registry = { chart: entry('c', 'Chart') };
    const pairs: Registry[] = [
      { ...chart, bad: entry('b', 'Bad', { run: 'open_chart', target: 'chart' }) },
      { bad: entry('b', 'Bad', { run: 'open_chart', provider: 'patients' }) },
      { ...chart, bad: entry('b', 'Bad', { target: 'chart', provider: 'patients' }) },
      { ...chart, bad: entry('b', 'Bad', { run: 'open_chart', target: 'chart', provider: 'patients' }) },
    ];
    for (const registry of pairs) {
      assert.deepEqual(codes(lint(registry, handlers(), [])), ['multiple-kind']);
    }

    const single: Registry = {
      chart: entry('c', 'Chart'),
      go: entry('g', 'Go', { run: 'open_chart' }),
      jump: entry('j', 'Jump', { target: 'chart' }),
      patients: entry('p', 'Patients', { provider: 'patients' }),
      plain: entry('a', 'Plain'),
      'plain.child': entry('k', 'Child', { run: 'open_chart' }),
    };
    assert.deepEqual(lint(single, handlers(), []), []);
  });

  it('rejects a provider submenu with static children', () => {
    const bad: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
      'patients.one': entry('o', 'One', { run: 'open_chart' }),
    };
    const errors = lint(bad, handlers(), []);
    assert.deepEqual(codes(errors), ['provider-children']);
    assert.equal(errors[0]?.id, 'patients');
    assert.deepEqual(errors[0]?.ids, ['patients.one']);

    const good: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
      chart: entry('c', 'Chart', { run: 'open_chart' }),
    };
    assert.deepEqual(lint(good, handlers(), []), []);
  });
});

function scheduleNoops(): Handlers {
  const noop = () => {};
  const people: Provider = () => [];
  people.keystroke = true;
  return handlersFor(
    {
      ...shellRun({ write: noop, signOut: noop, clearPatient: noop, togglePrivacy: noop, registerPatient: noop }),
      ...scheduleRun({
        goto_schedule: noop,
        goto_office: noop,
        open_day: noop,
        find_opening_clear: noop,
        recall_due: noop,
        recall_unbooked: noop,
        recall_book: noop,
        recall_back: noop,
        recall_outcome: noop,
        goto_today: noop,
        goto_next: noop,
        goto_previous: noop,
        open_patient_chart: noop,
        goto_recall: noop,
        goto_next_visit: noop,
        goto_previous_visit: noop,
        show_next_visit: noop,
        book_appointment: noop,
        book_from_plan: noop,
        view_operatory: noop,
        view_provider: noop,
        toggle_week: noop,
        toggle_density: noop,
        confirm_appointment: noop,
        leave_message: noop,
        mark_arrived: noop,
        seat_patient: noop,
        check_out: noop,
        reschedule_appointment: noop,
        find_opening_30: noop,
        find_opening_60: noop,
        find_opening_90: noop,
        mark_no_show: noop,
        cancel_appointment: noop,
      }),
    },
    { people },
  );
}

function menu(overlay: MenuOverlay | { type: 'closed' } | { type: 'keys'; filter: string }): MenuOverlay {
  if (overlay.type !== 'menu') throw new Error('expected a menu');
  return overlay;
}

describe('schedule registry', () => {
  it('passes lint with the day book handlers and hotkey routes', () => {
    assert.deepEqual(lint(scheduleRegistry, scheduleNoops(), Object.values(scheduleHotkeys)), []);
  });

  it('maps the direct hotkeys onto go to, visits, chart, find and help, with no bare key for undo', () => {
    assert.deepEqual(scheduleHotkeys, {
      '[': 'goto.previous',
      ']': 'goto.next',
      '/': 'find',
      '?': 'help',
      Enter: 'goto.chart',
    });
  });

  it('puts find patient on f and the patient menu on p on the schedule root', () => {
    const listed = rows(scheduleRegistry, '', { permissions: [], screen: 'schedule' }, scheduleNoops());
    assert.deepEqual(
      listed.map((row) => [row.id, row.key]),
      [
        ['find', 'f'],
        ['patient', 'p'],
        ['opening', 'o'],
        ['goto', 'g'],
        ['view', 'v'],
        ['dayend', 'd'],
        ['reports', 't'],
        ['setup', 's'],
        ['help', '?'],
        ['tasks', 'w'],
        ['signout', 'q'],
      ],
    );
  });

  it('lists the patient rows disabled with the reason when no patient is current', () => {
    const listed = rows(scheduleRegistry, 'patient', { permissions: ['chart.view', 'schedule.book'] }, scheduleNoops());
    assert.deepEqual(
      listed.map((row) => [row.id, row.key, row.disabled, row.reason]),
      [
        ['patient.chart', 'c', true, 'Find a patient first'],
        ['patient.book', 'b', true, 'Find a patient first'],
        ['patient.book_plan', 'k', true, 'Find a patient first'],
        ['patient.emergency', 'g', true, 'Find a patient first'],
        ['patient.next', 'n', true, 'Find a patient first'],
        ['patient.schedule', 's', true, 'Find a patient first'],
        ['patient.register', 'r', undefined, undefined],
        ['patient.insurance', 'i', true, 'Find a patient first'],
        ['patient.verify_coverage', 'y', true, 'Find a patient first'],
        ['patient.predetermination', 'e', true, 'Find a patient first'],
        ['patient.predetermination_request', 'q', true, 'Find a patient first'],
        ['patient.details', 'd', true, 'Find a patient first'],
        ['patient.update', 'u', true, 'Find a patient first'],
        ['patient.provider', 'v', true, 'Find a patient first'],
        ['patient.follow_up_owner', 'w', true, 'Find a patient first'],
        ['patient.recall_plan', 'h', true, 'Find a patient first'],
        ['patient.referral', 'a', true, 'Find a patient first'],
        ['patient.outreach', 'o', true, 'Find a patient first'],
        ['patient.follow_up', 'f', true, 'Find a patient first'],
        ['patient.ledger', 'l', true, 'Find a patient first'],
        ['patient.membership', 'p', true, 'Find a patient first'],
        ['patient.claims', 'm', true, 'Find a patient first'],
        ['patient.estimate', 't', true, 'Find a patient first'],
        ['patient.communication', 'z', true, 'Find a patient first'],
        ['patient.forms', 'j', true, 'Find a patient first'],
        ['patient.merge', '2', true, 'Find a patient first'],
        ['patient.clear', 'x', true, 'Find a patient first'],
      ],
    );
  });

  it('enables the patient rows when a patient is current', () => {
    const listed = rows(
      scheduleRegistry,
      'patient',
      { permissions: ['chart.view', 'schedule.book'], current: dmitri },
      scheduleNoops(),
    );
    assert.deepEqual(
      listed.map((row) => [row.id, row.disabled, row.reason]),
      [
        ['patient.chart', undefined, undefined],
        ['patient.book', undefined, undefined],
        ['patient.book_plan', undefined, undefined],
        ['patient.emergency', undefined, undefined],
        ['patient.schedule', undefined, undefined],
        ['patient.register', undefined, undefined],
        ['patient.insurance', undefined, undefined],
        ['patient.verify_coverage', undefined, undefined],
        ['patient.predetermination', undefined, undefined],
        ['patient.predetermination_request', undefined, undefined],
        ['patient.details', undefined, undefined],
        ['patient.update', undefined, undefined],
        ['patient.provider', undefined, undefined],
        ['patient.follow_up_owner', undefined, undefined],
        ['patient.recall_plan', undefined, undefined],
        ['patient.referral', undefined, undefined],
        ['patient.outreach', undefined, undefined],
        ['patient.follow_up', undefined, undefined],
        ['patient.ledger', undefined, undefined],
        ['patient.membership', undefined, undefined],
        ['patient.claims', undefined, undefined],
        ['patient.estimate', undefined, undefined],
        ['patient.communication', undefined, undefined],
        ['patient.forms', undefined, undefined],
        ['patient.merge', undefined, undefined],
        ['patient.clear', undefined, undefined],
      ],
    );
  });

  it('hides show next visit when the current patient has no next visit and shows it when they have one', () => {
    const none = rows(scheduleRegistry, 'patient', { permissions: [], current: dmitri }, scheduleNoops());
    assert.equal(none.some((row) => row.id === 'patient.next'), false);
    const visit = { appointmentId: 'visit', officeId: 'office', date: '2026-11-08' };
    const shown = rows(scheduleRegistry, 'patient', { permissions: [], current: { ...dmitri, nextVisit: visit } }, scheduleNoops());
    const next = shown.find((row) => row.id === 'patient.next');
    assert.equal(next?.label, 'Show next visit');
    assert.equal(next?.disabled, undefined);
  });

  it('dims book appointment until the user holds schedule.book', () => {
    const locked = rows(scheduleRegistry, 'patient', { permissions: [], current: dmitri }, scheduleNoops());
    const denied = locked.find((row) => row.id === 'patient.book');
    assert.equal(denied?.label, 'Book appointment');
    assert.equal(denied?.key, 'b');
    assert.equal(denied?.dimmed, true);
    assert.equal(denied?.permission, 'schedule.book');
    const open = rows(scheduleRegistry, 'patient', { permissions: ['schedule.book'], current: dmitri }, scheduleNoops());
    assert.equal(open.find((row) => row.id === 'patient.book')?.dimmed, false);
  });

  it('checks density when the day is compact and privacy when names are hidden', () => {
    const on = rows(scheduleRegistry, 'view', { permissions: [], screen: 'schedule', density: 'compact', privacy: true }, scheduleNoops());
    assert.deepEqual(
      on.filter((row) => !row.id.match(/operatory|provider|week/)).map((row) => [row.id, row.checked]),
      [
        ['view.density', true],
        ['view.privacy', true],
      ],
    );
    const off = rows(
      scheduleRegistry,
      'view',
      { permissions: [], screen: 'schedule', density: 'comfortable', privacy: false },
      scheduleNoops(),
    );
    assert.deepEqual(
      off.filter((row) => !row.id.match(/operatory|provider|week/)).map((row) => [row.id, row.checked]),
      [
        ['view.density', false],
        ['view.privacy', false],
      ],
    );
  });

  it('checks the operatory view by default, the provider view when chosen, and week when the span is a week', () => {
    const checks = (context: { view?: 'operatory' | 'provider'; span?: 'day' | 'week' }) =>
      rows(scheduleRegistry, 'view', { permissions: [], screen: 'schedule', ...context }, scheduleNoops())
        .filter((row) => ['view.operatory', 'view.provider', 'view.week'].includes(row.id))
        .map((row) => [row.id, row.key, row.checked]);
    assert.deepEqual(checks({}), [
      ['view.operatory', 'o', true],
      ['view.provider', 'p', false],
      ['view.week', 'w', false],
    ]);
    assert.deepEqual(checks({ view: 'provider', span: 'week' }), [
      ['view.operatory', 'o', false],
      ['view.provider', 'p', true],
      ['view.week', 'w', true],
    ]);
  });

  for (const span of ['day', 'week'] as const) {
    it(`labels bracket navigation by the ${span} span and keeps the Go to group intact`, () => {
      const ctx: MenuContext = { permissions: [], screen: 'schedule', span };
      const registered = scheduleNoops();
      const listed = rows(scheduleRegistry, 'goto', ctx, registered);
      assert.deepEqual(listed.map((row) => [row.id, row.label]), [
        ['goto.schedule', 'Schedule'],
        ['goto.today', 'Today'],
        ['goto.next', `Next ${span}`],
        ['goto.previous', `Previous ${span}`],
        ['goto.recall', 'Recall list'],
        ['goto.waitlist', 'Waitlist'],
        ['goto.tasks', 'Tasks'],
        ['goto.intake_requests', 'Intake requests'],
        ['goto.attention', 'Needs attention'],
        ['goto.unscheduled', 'Unscheduled and ASAP'],
        ['goto.reviews', 'Break-glass reviews'],
        ['goto.record_bundle', 'Record bundle'],
        ['goto.worklists', 'Worklists'],
        ['goto.import', 'Import remittance'],
        ['goto.office', 'Office'],
        ...(span === 'week' ? [['goto.open_day', 'Open a day']] : []),
        ['goto.chart', 'Chart'],
        ['goto.next_visit', 'Next visit'],
        ['goto.previous_visit', 'Previous visit'],
      ]);
      const items = keybindings(scheduleRegistry, scheduleHotkeys, ctx, registered, scheduleRootTitle);
      assert.deepEqual(
        items.filter((item) => item.hotkeys.includes('[') || item.hotkeys.includes(']')),
        [
          { id: 'goto.next', group: 'Go to', label: `Next ${span}`, path: ['g', 'n'], hotkeys: [']'] },
          { id: 'goto.previous', group: 'Go to', label: `Previous ${span}`, path: ['g', 'p'], hotkeys: ['['] },
        ],
      );
      assert.deepEqual(
        filter(scheduleRegistry, 'goto', ` ${span}`, ctx, registered).map((row) => row.label),
        span === 'day' ? ['Today', `Next ${span}`, `Previous ${span}`] : [`Next ${span}`, `Previous ${span}`],
      );
      assert.deepEqual(
        filter(scheduleRegistry, 'goto', `next ${span}`, ctx, registered).map((row) => row.label),
        [`Next ${span}`],
      );
    });
  }

  it('lists next day as g then n, with the bracket hotkey beside it', () => {
    const items = keybindings(scheduleRegistry, scheduleHotkeys, context(), scheduleNoops(), scheduleRootTitle);
    const next = items.find((item) => item.id === 'goto.next');
    const visit = items.find((item) => item.id === 'goto.next_visit');
    assert.deepEqual(next?.path, ['g', 'n']);
    assert.deepEqual(next?.hotkeys, [']']);
    assert.deepEqual(visit?.path, ['g', 'j']);
    assert.deepEqual(visit?.hotkeys, []);
    assert.deepEqual(
      filterKeybindings(items, 'dens').map((item) => item.id),
      ['view.density'],
    );
  });

  it('lists find patient on f and on the slash hotkey', () => {
    const items = keybindings(scheduleRegistry, scheduleHotkeys, context(), scheduleNoops(), scheduleRootTitle);
    const find = items.find((item) => item.id === 'find');
    assert.equal(find?.label, 'Find patient');
    assert.deepEqual(find?.path, ['f']);
    assert.deepEqual(find?.hotkeys, ['/']);
    assert.deepEqual(
      filterKeybindings(items, '/').map((item) => item.id),
      ['find'],
    );
    assert.deepEqual(
      filterKeybindings(items, 'find').map((item) => item.id),
      ['find', 'opening.30', 'opening.60', 'opening.90'],
    );
  });

  it('lists every direct hotkey beside its target label', () => {
    const items = keybindings(
      scheduleRegistry,
      scheduleHotkeys,
      context(['chart.view'], {}, {
        current: {
          patientId: 'p-marisol',
          chartId: 'c-marisol',
          name: 'Marisol Vega',
          chartNumber: 'C-1001',
          nextVisit: null,
        },
      }),
      scheduleNoops(),
      scheduleRootTitle,
    );
    const byHotkey = new Map<string, string>();
    for (const item of items) {
      for (const hotkey of item.hotkeys) byHotkey.set(hotkey, item.label);
    }
    assert.deepEqual(Object.fromEntries(byHotkey), {
      '[': 'Previous day',
      ']': 'Next day',
      '/': 'Find patient',
      '?': 'Keybindings',
      Enter: 'Chart',
    });
    assert.equal(items.find((item) => item.id === 'goto.chart')?.label, 'Chart');
    assert.deepEqual(items.find((item) => item.id === 'patient.chart')?.hotkeys, []);
  });

  it('hides appointment when no visit is selected', () => {
    const listed = rows(
      scheduleRegistry,
      '',
      { permissions: ['schedule.book', 'schedule.flow'], allowedActions: ['arrive', 'cancel'] },
      scheduleNoops(),
    );
    assert.equal(
      listed.some((row) => row.id === 'appointment' || row.key === 'a'),
      false,
    );
  });

  it('lists every appointment action and disables the ones the visit does not allow', () => {
    const allowed = ['confirm', 'arrive', 'left_message', 'reschedule', 'rebook', 'cancel'];
    const ctx: MenuContext = {
      permissions: ['schedule.book', 'schedule.flow'],
      screen: 'schedule', selection: 'visit-1',
      allowedActions: allowed,
      patientName: 'Amara Castellanos',
      visitTime: '11:20 AM–12:00 PM',
    };
    const root = rows(scheduleRegistry, '', ctx, scheduleNoops());
    assert.equal(root.find((row) => row.id === 'appointment')?.key, 'a');
    assert.deepEqual(
      rows(scheduleRegistry, 'appointment', ctx, scheduleNoops()).map((row) => [row.id, row.disabled === true]),
      [
        ['appointment.confirm', false],
        ['appointment.left_message', false],
        ['appointment.arrive', false],
        ['appointment.seat', true],
        ['appointment.check_out', true],
        ['appointment.reschedule', false],
        ['appointment.try_in', true],
        ['appointment.lab_contact', true],
        ['appointment.provider_late', false],
        ['appointment.book_next_recall', false],
        ['appointment.good_faith_estimate', false],
        ['appointment.scan_card', false],
        ['appointment.deposit', true],
        ['appointment.no_show', true],
        ['appointment.cancel', false],
      ],
    );
  });

  it('lists 30, 60 and 90 minute openings and checks only the active length', () => {
    const active = rows(
      scheduleRegistry,
      'opening',
      { permissions: [], screen: 'schedule', openingMinutes: 60 },
      scheduleNoops(),
    );
    assert.deepEqual(
      active.map((row) => [row.key, row.label, row.checked]),
      [
        ['3', '30 min', false],
        ['6', '60 min', true],
        ['9', '90 min', false],
        ['x', 'Remove filter', false],
      ],
    );
    const none = rows(scheduleRegistry, 'opening', { permissions: [], screen: 'schedule' }, scheduleNoops());
    assert.deepEqual(
      none.map((row) => row.checked),
      [false, false, false],
    );
  });

  it('enables reschedule on m only when the visit allows it', () => {
    const allowed: MenuContext = {
      permissions: ['schedule.book'],
      screen: 'schedule', selection: 'visit-1',
      allowedActions: ['reschedule'],
    };
    assert.deepEqual(
      rows(scheduleRegistry, 'appointment', allowed, scheduleNoops())
        .filter((row) => row.disabled !== true)
        .map((row) => [row.id, row.key, row.dimmed]),
      [
        ['appointment.reschedule', 'm', false],
        ['appointment.provider_late', 'd', false],
        ['appointment.book_next_recall', 'k', false],
        ['appointment.good_faith_estimate', 'g', true],
        ['appointment.scan_card', 'i', true],
      ],
    );
    const blocked = rows(
      scheduleRegistry,
      'appointment',
      { ...allowed, allowedActions: ['confirm'] },
      scheduleNoops(),
    ).find((row) => row.id === 'appointment.reschedule');
    assert.equal(blocked?.disabled, true);
    assert.equal(blocked?.reason, 'Not allowed for this visit now');
  });

  it('dims reschedule until the user holds schedule.book', () => {
    const listed = rows(
      scheduleRegistry,
      'appointment',
      { permissions: [], screen: 'schedule', selection: 'visit-1', allowedActions: ['reschedule'] },
      scheduleNoops(),
    );
    const row = listed.find((entry) => entry.id === 'appointment.reschedule');
    assert.equal(row?.key, 'm');
    assert.equal(row?.dimmed, true);
    assert.equal(row?.permission, 'schedule.book');
  });

  it('keeps appointment listed with every endpoint action disabled and Book next recall enabled when the visit allows no endpoint action', () => {
    const ctx: MenuContext = {
      permissions: ['schedule.book', 'schedule.flow'],
      screen: 'schedule', selection: 'visit-1',
      allowedActions: ['rebook', 'unconfirm'],
    };
    assert.equal(
      rows(scheduleRegistry, '', ctx, scheduleNoops()).some((row) => row.id === 'appointment'),
      true,
    );
    assert.deepEqual(
      rows(scheduleRegistry, 'appointment', ctx, scheduleNoops()).map((row) => row.disabled === true),
      [true, true, true, true, true, true, true, true, true, false, false, false, true, true, true],
    );
  });

  it('dims arrive seat and check out when the user lacks schedule.flow', () => {
    const ctx: MenuContext = {
      permissions: ['schedule.book'],
      screen: 'schedule', selection: 'visit-1',
      allowedActions: ['confirm', 'left_message', 'arrive', 'seat', 'check_out', 'no_show', 'cancel'],
      holders: { 'schedule.flow': ['Front desk', 'Office manager'] },
    };
    const listed = rows(scheduleRegistry, 'appointment', ctx, scheduleNoops());
    assert.deepEqual(
      listed.map((row) => [row.key, row.dimmed, row.permission]),
      [
        ['c', false, undefined],
        ['l', false, undefined],
        ['r', true, 'schedule.flow'],
        ['s', true, 'schedule.flow'],
        ['o', true, 'schedule.flow'],
        ['m', false, undefined],
        ['t', false, undefined],
        ['w', true, 'patient.edit'],
        ['d', false, undefined],
        ['k', false, undefined],
        ['g', true, 'patient.view'],
        ['i', true, 'patient.edit'],
        ['e', true, 'money.receive'],
        ['n', false, undefined],
        ['x', false, undefined],
      ],
    );
    const denied = pressMenu(openRoot(), 'a', scheduleRegistry, ctx, scheduleNoops());
    const arrive = pressMenu(menu(denied?.overlay ?? { type: 'closed' }), 'r', scheduleRegistry, ctx, scheduleNoops());
    const overlay = menu(arrive?.overlay ?? { type: 'closed' });
    assert.equal(overlay.denied, 'schedule.flow');
    assert.equal(arrive?.run, null);
    const screen = menuScreen(scheduleRegistry, overlay, ctx, scheduleNoops(), scheduleRootTitle);
    assert.equal(screen.denied, deniedMessage('schedule.flow', ['Front desk', 'Office manager']));
  });

  it('runs the cancel flow directly and asks a static confirm for no-show with the patient and the time', () => {
    const ctx: MenuContext = {
      permissions: ['schedule.book', 'schedule.flow'],
      screen: 'schedule', selection: 'visit-1',
      allowedActions: ['no_show', 'cancel'],
      patientName: 'Colm Reardon',
      visitTime: '1:30–2:30 PM',
    };
    const opened = pressMenu(openRoot(), 'a', scheduleRegistry, ctx, scheduleNoops());
    const cancel = pressMenu(menu(opened?.overlay ?? { type: 'closed' }), 'x', scheduleRegistry, ctx, scheduleNoops());
    assert.equal(cancel?.run, 'cancel_appointment');
    assert.equal(cancel?.overlay.type, 'closed');

    const again = pressMenu(openRoot(), 'a', scheduleRegistry, ctx, scheduleNoops());
    const missed = pressMenu(menu(again?.overlay ?? { type: 'closed' }), 'n', scheduleRegistry, ctx, scheduleNoops());
    const missing = menu(missed?.overlay ?? { type: 'closed' });
    const missedScreen = menuScreen(scheduleRegistry, missing, ctx, scheduleNoops(), scheduleRootTitle);
    assert.equal(missedScreen.confirm?.prompt, 'No-show Colm Reardon 1:30–2:30 PM?');
  });
});

describe('keybindings', () => {
  it('lists a provider entry that has no static children and does not call the provider', () => {
    let provided = 0;
    const registered = handlers();
    registered.provider.patients = () => {
      provided += 1;
      return [{ value: 'ivy', label: 'Ivy Chen' }];
    };
    const registry: Registry = {
      find: entry('f', 'Find patient', { provider: 'patients' }),
      empty: entry('e', 'Empty'),
      goto: entry('g', 'Go to'),
      'goto.next': entry('n', 'Next day', { run: 'open_chart' }),
    };
    const items = keybindings(registry, { '/': 'find', ']': 'goto.next' }, context(), registered, 'Schedule');
    assert.equal(provided, 0);
    assert.deepEqual(
      items.map((item) => [item.id, item.group, item.label, item.path, item.hotkeys]),
      [
        ['find', 'Schedule', 'Find patient', ['f'], ['/']],
        ['goto.next', 'Go to', 'Next day', ['g', 'n'], [']']],
      ],
    );
  });
});

describe('menu keys', () => {
  const registered = () => scheduleNoops();

  it('selects a row by its key and runs the next day action', () => {
    const opened = openRoot();
    const goto = pressMenu(opened, 'g', scheduleRegistry, context(), registered());
    assert.deepEqual(menu(goto?.overlay ?? { type: 'closed' }).stack.map((frame) => frame.menuId), ['', 'goto']);
    const next = pressMenu(menu(goto?.overlay ?? { type: 'closed' }), 'n', scheduleRegistry, context(), registered());
    assert.deepEqual(next, { overlay: { type: 'closed' }, run: 'goto_next', route: 'goto.next' });
  });

  it('treats an uppercase letter as the same row key', () => {
    const goto = pressMenu(openRoot(), 'G', scheduleRegistry, context(), registered());
    assert.deepEqual(menu(goto?.overlay ?? { type: 'closed' }).stack.map((frame) => frame.menuId), ['', 'goto']);
  });

  it('starts a filter when the letter is not a row key, then enter runs the highlighted row', () => {
    let overlay = openRoot();
    for (const key of ['d', 'e', 'n', 's']) {
      const step = pressMenu(overlay, key, filterRegistry, context(), registered());
      overlay = menu(step?.overlay ?? { type: 'closed' });
    }
    assert.equal(overlay.stack[0]?.filter, 'dens');
    const screen = menuScreen(filterRegistry, overlay, context(), registered(), scheduleRootTitle);
    assert.equal(screen.rows[0]?.id, 'view.density');
    assert.deepEqual(screen.rows[0]?.pieces, [
      { text: 'Dens', match: true },
      { text: 'ity', match: false },
    ]);
    const chosen = pressMenu(overlay, 'Enter', filterRegistry, context(), registered());
    assert.deepEqual(chosen, { overlay: { type: 'closed' }, run: 'toggle_density', route: 'view.density' });
  });

  it('starts the filter with space when space is not a row key', () => {
    const started = pressMenu(openRoot(), ' ', scheduleRegistry, context(), registered());
    const overlay = menu(started?.overlay ?? { type: 'closed' });
    assert.equal(overlay.stack[0]?.filter, ' ');
    assert.equal(started?.run, null);
    assert.equal(overlay.stack.map((frame) => frame.menuId).join('/'), '');
  });

  it('keeps typing in the filter once it has text, even when a letter matches a row', () => {
    const started = pressMenu(openRoot(), 'd', filterRegistry, context(), registered());
    const typed = pressMenu(menu(started?.overlay ?? { type: 'closed' }), 'n', filterRegistry, context(), registered());
    assert.equal(menu(typed?.overlay ?? { type: 'closed' }).stack[0]?.filter, 'dn');
    assert.equal(typed?.run, null);
  });

  it('clears the filter, goes back one level, then closes on escape', () => {
    const goto = pressMenu(openRoot(), 'g', scheduleRegistry, context(), registered());
    const typed = pressMenu(menu(goto?.overlay ?? { type: 'closed' }), 'z', scheduleRegistry, context(), registered());
    const cleared = pressMenu(menu(typed?.overlay ?? { type: 'closed' }), 'Escape', scheduleRegistry, context(), registered());
    const atGoto = menu(cleared?.overlay ?? { type: 'closed' });
    assert.equal(atGoto.stack.map((frame) => frame.menuId).join('/'), '/goto');
    assert.equal(atGoto.stack[1]?.filter, '');
    const root = pressMenu(atGoto, 'Escape', scheduleRegistry, context(), registered());
    assert.deepEqual(menu(root?.overlay ?? { type: 'closed' }).stack.map((frame) => frame.menuId), ['']);
    const closed = pressMenu(menu(root?.overlay ?? { type: 'closed' }), 'Escape', scheduleRegistry, context(), registered());
    assert.deepEqual(closed, { overlay: { type: 'closed' }, run: null });
  });

  it('escape from a chosen patient restores the search with its filter, then clears it, returns to the schedule and closes', () => {
    const found = { patientId: 'tobias', chartId: 'chart', name: 'Tobias Marchetti', chartNumber: null, nextVisit: null };
    const opened = pressMenu(openRoot(), 'f', scheduleRegistry, context(['patient.view']), registered());
    let overlay = supplyProviderRows(
      menu(opened?.overlay ?? { type: 'closed' }),
      providerRows('find', [{ value: 'tobias', label: 'Tobias Marchetti', description: 'C-1017' }]),
    );
    for (const letter of 'Marchetti') {
      const typed = pressMenu(overlay, letter, scheduleRegistry, context(), registered());
      overlay = menu(typed?.overlay ?? { type: 'closed' });
    }
    const picked = pressMenu(overlay, 'Enter', scheduleRegistry, context(), registered());
    assert.equal(picked?.pick, 'find.tobias');
    const chosen: MenuOverlay = {
      ...overlay,
      stack: [...overlay.stack, { menuId: 'patient', filter: '', index: 0, prompt: found.name }],
    };
    const atPatient = menuScreen(scheduleRegistry, chosen, context([], {}, { current: found }), registered(), scheduleRootTitle);
    assert.deepEqual(
      atPatient.rows.map((row) => row.id),
      [
        'patient.chart',
        'patient.book',
        'patient.book_plan',
        'patient.emergency',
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
        'patient.merge',
        'patient.clear',
      ],
    );
    const search = pressMenu(chosen, 'Escape', scheduleRegistry, context([], {}, { current: found }), registered());
    const atSearch = menu(search?.overlay ?? { type: 'closed' });
    assert.deepEqual(atSearch.stack.map((frame) => frame.menuId), ['', 'find']);
    assert.equal(atSearch.stack[1]?.filter, 'Marchetti');
    const cleared = pressMenu(atSearch, 'Escape', scheduleRegistry, context(), registered());
    const emptied = menu(cleared?.overlay ?? { type: 'closed' });
    assert.deepEqual(emptied.stack.map((frame) => frame.menuId), ['', 'find']);
    assert.equal(emptied.stack[1]?.filter, '');
    const root = pressMenu(emptied, 'Escape', scheduleRegistry, context(), registered());
    assert.deepEqual(menu(root?.overlay ?? { type: 'closed' }).stack.map((frame) => frame.menuId), ['']);
    const closed = pressMenu(menu(root?.overlay ?? { type: 'closed' }), 'Escape', scheduleRegistry, context(), registered());
    assert.deepEqual(closed, { overlay: { type: 'closed' }, run: null });
  });

  it('goes back one level on backspace when the filter is empty', () => {
    const goto = pressMenu(openRoot(), 'g', scheduleRegistry, context(), registered());
    const back = pressMenu(menu(goto?.overlay ?? { type: 'closed' }), 'Backspace', scheduleRegistry, context(), registered());
    assert.deepEqual(menu(back?.overlay ?? { type: 'closed' }).stack.map((frame) => frame.menuId), ['']);
    assert.equal(back?.run, null);
  });

  it('moves the highlight with the arrow keys and enter selects that row', () => {
    const started = pressMenu(openRoot(), 'd', filterRegistry, context(), registered());
    const filtering = menu(started?.overlay ?? { type: 'closed' });
    const first = menuScreen(filterRegistry, filtering, context(), registered(), scheduleRootTitle);
    assert.deepEqual(
      first.rows.map((row) => row.id),
      [
        'help',
        'find',
        'opening',
        'tasks',
        'view.density',
        'setup.dhmo_plan',
        'patient.register',
        'goto.schedule',
        'goto.today',
        'goto.next',
        'goto.previous',
        'goto.tasks',
        'goto.attention',
        'goto.unscheduled',
        'goto.import',
        'view.provider',
        'setup.close_day',
        'setup.second_factor',
        'setup.provider_network',
        'setup.idle_lock',
        'setup.referral_providers',
        'setup.policies',
        'setup.export',
        'tasks.open',
        'tasks.new',
      ],
    );
    assert.equal(first.rows.find((row) => row.highlighted)?.id, 'help');
    const once = pressMenu(filtering, 'ArrowDown', filterRegistry, context(), registered());
    const afterOne = menuScreen(
      filterRegistry,
      menu(once?.overlay ?? { type: 'closed' }),
      context(),
      registered(),
      scheduleRootTitle,
    );
    assert.equal(afterOne.rows.find((row) => row.highlighted)?.id, 'opening');
    const twice = pressMenu(menu(once?.overlay ?? { type: 'closed' }), 'ArrowDown', filterRegistry, context(), registered());
    const thrice = pressMenu(menu(twice?.overlay ?? { type: 'closed' }), 'ArrowDown', filterRegistry, context(), registered());
    const fourth = pressMenu(menu(thrice?.overlay ?? { type: 'closed' }), 'ArrowDown', filterRegistry, context(), registered());
    const screen = menuScreen(
      filterRegistry,
      menu(fourth?.overlay ?? { type: 'closed' }),
      context(),
      registered(),
      scheduleRootTitle,
    );
    assert.equal(screen.rows.find((row) => row.highlighted)?.id, 'goto.today');
    const chosen = pressMenu(menu(fourth?.overlay ?? { type: 'closed' }), 'Enter', filterRegistry, context(), registered());
    assert.deepEqual(chosen, { overlay: { type: 'closed' }, run: 'goto_today', route: 'goto.today' });
  });

  it('shows a confirm row and enter runs the action', () => {
    const registry: Registry = {
      complete: entry('d', 'Complete', { run: 'complete_procedure', confirm: true }),
    };
    const asked = pressMenu(openRoot(), 'd', registry, context(['chart.edit']), handlers());
    const confirming = menu(asked?.overlay ?? { type: 'closed' });
    assert.equal(confirming.confirmId, 'complete');
    const screen = menuScreen(registry, confirming, context(['chart.edit']), handlers(), 'Schedule');
    assert.equal(screen.title, 'Confirm');
    assert.equal(screen.confirm?.prompt, 'Confirm Complete?');
    const accepted = pressMenu(confirming, 'Enter', registry, context(['chart.edit']), handlers());
    assert.deepEqual(accepted, { overlay: { type: 'closed' }, run: 'complete_procedure', route: 'complete' });
    const declined = pressMenu(confirming, 'Escape', registry, context(['chart.edit']), handlers());
    assert.equal(menu(declined?.overlay ?? { type: 'closed' }).confirmId, null);
  });

  it('opens help from the question mark and filters the key list', () => {
    const help = pressMenu(openRoot(), '?', scheduleRegistry, context(), registered());
    assert.deepEqual(help, { overlay: { type: 'closed' }, run: 'show_keybindings', route: 'help' });
    const summoned = followSummon(scheduleRegistry, 'help', context(), registered());
    assert.equal(summoned.run, 'show_keybindings');
    const filtered = pressKeys({ type: 'keys', filter: 'den' }, 's');
    assert.deepEqual(filtered, { type: 'keys', filter: 'dens' });
    const closed = pressKeys({ type: 'keys', filter: 'dens' }, 'Escape');
    assert.deepEqual(closed, { type: 'closed' });
  });

  it('leaves the menu in place when the chosen action is denied', () => {
    const registry: Registry = {
      adjust: entry('a', 'Adjust', { permission: 'money.adjust', run: 'open_chart' }),
    };
    const denied = pressMenu(openRoot(), 'a', registry, context(), handlers());
    const overlay = menu(denied?.overlay ?? { type: 'closed' });
    assert.equal(overlay.denied, 'money.adjust');
    assert.equal(denied?.run, null);
    const screen = menuScreen(registry, overlay, context(), handlers(), 'Schedule');
    assert.equal(screen.denied, 'Needs money.adjust. No role grants it.');
  });
});

describe('denied message', () => {
  it('says no role grants a permission that nobody holds', () => {
    assert.equal(deniedMessage('money.adjust', []), 'Needs money.adjust. No role grants it.');
  });

  it('names the single role that holds the permission', () => {
    assert.equal(deniedMessage('schedule.book', ['Front Desk']), 'Needs schedule.book. Front Desk can do this.');
  });

  it('joins two holding roles with or', () => {
    assert.equal(
      deniedMessage('money.adjust', ['Billing', 'Office Manager']),
      'Needs money.adjust. Billing or Office Manager can do this.',
    );
  });

  it('joins three or more holding roles with commas and a final or', () => {
    assert.equal(
      deniedMessage('chart.edit', ['Billing', 'Front Desk', 'Office Manager']),
      'Needs chart.edit. Billing, Front Desk or Office Manager can do this.',
    );
    assert.equal(
      deniedMessage('chart.view', ['Billing', 'Front Desk', 'Office Manager', 'Owner']),
      'Needs chart.view. Billing, Front Desk, Office Manager or Owner can do this.',
    );
  });
});

describe('provider rows', () => {
  it('suffixes colliding provider slugs with -2 and -3', () => {
    assert.deepEqual(providerRowIds('find', ['Ivy', 'ivy', 'IVY']), ['find.ivy', 'find.ivy-2', 'find.ivy-3']);
    assert.deepEqual(providerRowIds('find', ['ivy', 'ivy', 'ivy-2']), ['find.ivy', 'find.ivy-2', 'find.ivy-2-2']);
    assert.deepEqual(providerRowIds('find', ['   ', '@@@']), ['find.item', 'find.item-2']);
  });

  it('lists supplied provider rows and does not call the provider while opening', () => {
    let calls = 0;
    const registered = handlers();
    registered.provider.patients = () => {
      calls += 1;
      return [];
    };
    const registry: Registry = {
      patients: entry('p', 'Patients', { provider: 'patients' }),
    };
    const opened = pressMenu(openRoot(), 'p', registry, context(), registered);
    assert.equal(calls, 0);
    const overlay = supplyProviderRows(
      menu(opened?.overlay ?? { type: 'closed' }),
      providerRows('patients', [
        { value: 'Ivy', label: 'Ivy Chen', key: 'g' },
        { value: 'Ivy', label: 'Ivy Cole' },
      ]),
    );
    const screen = menuScreen(registry, overlay, context(), registered, 'Schedule');
    assert.deepEqual(
      screen.rows.map((row) => row.id),
      ['patients.ivy', 'patients.ivy-2'],
    );
    const typed = pressMenu(overlay, 'g', registry, context(), registered);
    assert.equal(menu(typed?.overlay ?? { type: 'closed' }).stack.at(-1)?.filter, 'g');
    assert.equal(typed?.run, null);
    assert.equal(typed?.pick, undefined);
    assert.equal(calls, 0);
  });

  it('keeps a privacy-masked provider row when the query matches the patient name', () => {
    const registry: Registry = {
      find: entry('f', 'Find patient', { provider: 'patients' }),
    };
    const opened = pressMenu(openRoot(), 'f', registry, context(), handlers());
    let overlay = supplyProviderRows(
      menu(opened?.overlay ?? { type: 'closed' }),
      providerRows('find', [
        {
          value: 'marisol',
          label: 'M. Vega',
          description: 'C-1001 · 2026-11-07',
          matchLabel: 'Marisol Vega',
        },
      ]),
    );
    for (const letter of 'Marisol') {
      const next = pressMenu(overlay, letter, registry, context(), handlers());
      overlay = menu(next?.overlay ?? { type: 'closed' });
    }
    const screen = menuScreen(registry, overlay, context(), handlers(), 'Schedule');
    assert.deepEqual(
      screen.rows.map((row) => [row.label, row.detail]),
      [['M. Vega', 'C-1001 · 2026-11-07']],
    );
  });

  it('types letters into an input step instead of opening a row', () => {
    const asked = pushInput(openRoot(), 'Tooth');
    const typed = pressMenu(asked, 'g', scheduleRegistry, context(), handlers());
    const overlay = menu(typed?.overlay ?? { type: 'closed' });
    assert.equal(overlay.stack.at(-1)?.filter, 'g');
    assert.equal(overlay.stack.at(-1)?.step, 'input');
    assert.equal(typed?.run, null);
    const screen = menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle);
    assert.equal(screen.mode, 'input');
    assert.deepEqual(
      screen.crumbs.map((crumb) => crumb.label),
      [scheduleRootTitle, 'Tooth'],
    );
  });

  it('echoes the parsed value of a typed step live as letters arrive', () => {
    let overlay: MenuOverlay = pushTyped({ type: 'closed' }, 'Date', { kind: 'date', today: '2026-11-10' });
    const shown = () => menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle);
    assert.deepEqual(shown().echo, {
      text: 'Type YYYY-MM-DD, today, tomorrow, +3d, -2d or a weekday like fri.',
      refused: true,
    });
    for (const letter of '+3d') {
      overlay = menu(pressMenu(overlay, letter, scheduleRegistry, context(), handlers())?.overlay ?? { type: 'closed' });
    }
    assert.deepEqual(shown().echo, { text: 'Friday, November 13, 2026', refused: false });
    assert.equal(shown().mode, 'input');
  });

  it('keeps a typed step open on enter with a refusal and resolves the canonical value once it parses', () => {
    let overlay: MenuOverlay = pushTyped({ type: 'closed' }, 'Time', { kind: 'time' });
    for (const letter of '25') {
      overlay = menu(pressMenu(overlay, letter, scheduleRegistry, context(), handlers())?.overlay ?? { type: 'closed' });
    }
    const refused = pressMenu(overlay, 'Enter', scheduleRegistry, context(), handlers());
    assert.equal(refused?.settle, undefined);
    assert.equal(refused?.run, null);
    const stillOpen = menu(refused?.overlay ?? { type: 'closed' });
    assert.equal(stillOpen.stack.at(-1)?.filter, '25');
    assert.equal(stillOpen.stack.at(-1)?.step, 'input');
    let fixed = stillOpen;
    for (const key of ['Backspace', 'Backspace', ...'2pm']) {
      fixed = menu(pressMenu(fixed, key, scheduleRegistry, context(), handlers())?.overlay ?? { type: 'closed' });
    }
    const accepted = pressMenu(fixed, 'Enter', scheduleRegistry, context(), handlers());
    assert.deepEqual(accepted?.settle, { type: 'resolve', value: '14:00' });
    assert.equal(accepted?.overlay.type, 'closed');
  });

  it('resolves a chosen select row and keeps a multiple select open while toggling', () => {
    const options = [
      { id: 'patel', label: 'Dr. Patel' },
      { id: 'nguyen', label: 'Dr. Nguyen' },
    ];
    const single = pushSelect({ type: 'closed' }, options, false);
    const chosen = activateRow(single, 'patel', scheduleRegistry, context(), handlers());
    assert.equal(chosen.settle?.type, 'resolve');
    if (chosen.settle?.type === 'resolve') assert.equal(chosen.settle.value, 'patel');
    assert.equal(chosen.overlay.type, 'closed');

    const multi = pushSelect({ type: 'closed' }, options, true);
    const toggled = activateRow(multi, 'nguyen', scheduleRegistry, context(), handlers());
    assert.equal(toggled.settle, undefined);
    if (toggled.overlay.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(scheduleRegistry, toggled.overlay, context(), handlers(), scheduleRootTitle);
    assert.equal(screen.mode, 'select');
    assert.equal(screen.rows.find((row) => row.id === 'nguyen')?.checked, true);
    assert.equal(screen.rows.find((row) => row.id === 'patel')?.checked, false);
  });
});

describe('a select that starts on a chosen option', () => {
  const options = [
    { id: 'amy', label: 'Amy Hart, DDS', key: '1' },
    { id: 'ben', label: 'Ben Ito, DDS', key: '2' },
    { id: 'cora', label: 'Cora Lee, RDH', key: '3' },
  ];

  function highlightedId(overlay: MenuOverlay): string | undefined {
    return menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle).rows.find((row) => row.highlighted)?.id;
  }

  it('highlights that option and Enter picks it, leaving the order of the list alone', () => {
    const overlay = pushSelect({ type: 'closed' }, options, false, 'Provider', 'cora') as MenuOverlay;
    assert.equal(highlightedId(overlay), 'cora');
    const screen = menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle);
    assert.deepEqual(screen.rows.map((row) => row.id), ['amy', 'ben', 'cora']);
    const action = pressMenu(overlay, 'Enter', scheduleRegistry, context(), handlers());
    assert.deepEqual(action?.settle, { type: 'resolve', value: 'cora' });
  });

  it('starts on the first row when the chosen option is not in the list', () => {
    const overlay = pushSelect({ type: 'closed' }, options, false, 'Provider', 'missing') as MenuOverlay;
    assert.equal(highlightedId(overlay), 'amy');
  });

  it('moves on from the chosen option with the arrows', () => {
    const overlay = pushSelect({ type: 'closed' }, options, false, 'Provider', 'ben') as MenuOverlay;
    const next = pressMenu(overlay, 'ArrowDown', scheduleRegistry, context(), handlers());
    assert.equal(highlightedId(next?.overlay as MenuOverlay), 'cora');
  });
});

describe('disabled select options', () => {
  const options = [
    { id: 'self', label: 'Self', key: 's', disabled: 'Under 18 needs a guardian' },
    { id: 'find', label: 'Find a person…', key: 'f' },
  ];

  function highlightedId(overlay: MenuOverlay): string | undefined {
    return menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle).rows.find((row) => row.highlighted)?.id;
  }

  function press(overlay: MenuOverlay, key: string) {
    const action = pressMenu(overlay, key, scheduleRegistry, context(), handlers());
    if (action === null) throw new Error('key ignored');
    return action;
  }

  it('highlights the first enabled option and Enter picks it', () => {
    const overlay = pushSelect({ type: 'closed' }, options, false) as MenuOverlay;
    assert.equal(highlightedId(overlay), 'find');
    assert.deepEqual(press(overlay, 'Enter').settle, { type: 'resolve', value: 'find' });
  });

  it('moves the arrows over enabled options only', () => {
    const three = [...options, { id: 'new', label: 'New person…', key: 'n' }];
    let overlay = pushSelect({ type: 'closed' }, three, false) as MenuOverlay;
    overlay = press(overlay, 'ArrowDown').overlay as MenuOverlay;
    assert.equal(highlightedId(overlay), 'new');
    overlay = press(overlay, 'ArrowDown').overlay as MenuOverlay;
    assert.equal(highlightedId(overlay), 'find');
    overlay = press(overlay, 'ArrowUp').overlay as MenuOverlay;
    assert.equal(highlightedId(overlay), 'new');
    assert.deepEqual(press(overlay, 'Enter').settle, { type: 'resolve', value: 'new' });
  });

  it('leaves a disabled option out of a typed filter', () => {
    let overlay = pushSelect({ type: 'closed' }, options, false) as MenuOverlay;
    overlay = press(overlay, 'e').overlay as MenuOverlay;
    const screen = menuScreen(scheduleRegistry, overlay, context(), handlers(), scheduleRootTitle);
    assert.deepEqual(screen.rows.map((row) => row.id), ['find']);
    assert.equal(screen.rows.some((row) => row.id === 'self'), false);
  });


  function opened() {
    const overlay = pushSelect({ type: 'closed' }, options, false);
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    return overlay;
  }

  it('shows the reason on a disabled option', () => {
    const screen = menuScreen(scheduleRegistry, opened(), context(), handlers(), scheduleRootTitle);
    const self = screen.rows.find((row) => row.id === 'self');
    assert.equal(self?.disabled, true);
    assert.equal(self?.reason, 'Under 18 needs a guardian');
    assert.equal(screen.rows.find((row) => row.id === 'find')?.disabled, undefined);
  });

  it('refuses a disabled option by its key and by activation', () => {
    const byKey = pressMenu(opened(), 's', scheduleRegistry, context(), handlers());
    assert.equal(byKey?.settle, undefined);
    assert.equal(byKey?.overlay.type, 'menu');
    const byActivation = activateRow(opened(), 'self', scheduleRegistry, context(), handlers());
    assert.equal(byActivation.settle, undefined);
    const enabled = pressMenu(opened(), 'f', scheduleRegistry, context(), handlers());
    assert.deepEqual(enabled?.settle, { type: 'resolve', value: 'find' });
  });

  it('carries a note on a select step and drops it on later steps or when resolved', () => {
    const note = 'Last visit Sep 14, 2024 · Hygienist Kim Alvarez · Radiographs Mar 2, 2023';
    const withNote = pushSelect(
      { type: 'closed' },
      [{ id: 'restorative', label: 'Restorative', key: 'r' }],
      false,
      'Appointment type',
      undefined,
      false,
      note,
    ) as MenuOverlay;
    const screenWithNote = menuScreen(scheduleRegistry, withNote, context(), handlers(), scheduleRootTitle);
    assert.equal(screenWithNote.note, note);

    const nextStep = pushSelect(
      withNote,
      [{ id: 'hannah', label: 'Hannah Brooks, RDH' }],
      false,
      'Provider',
    ) as MenuOverlay;
    const nextScreen = menuScreen(scheduleRegistry, nextStep, context(), handlers(), scheduleRootTitle);
    assert.equal(nextScreen.note, undefined);

    const withoutNote = pushSelect(
      { type: 'closed' },
      [{ id: 'restorative', label: 'Restorative', key: 'r' }],
      false,
      'Appointment type',
    ) as MenuOverlay;
    const plainScreen = menuScreen(scheduleRegistry, withoutNote, context(), handlers(), scheduleRootTitle);
    assert.equal(plainScreen.note, undefined);

    const resolved = pressMenu(withNote, 'r', scheduleRegistry, context(), handlers());
    assert.deepEqual(resolved?.settle, { type: 'resolve', value: 'restorative' });
    assert.equal(resolved?.overlay.type, 'closed');
  });
});

describe('visit order', () => {
  const visits = [
    { id: 'later', starts: '2026-11-07T09:00:00' },
    { id: 'early', starts: '2026-11-07T08:00:00' },
    { id: 'tied-b', starts: '2026-11-07T09:00:00' },
    { id: 'tied-a', starts: '2026-11-07T09:00:00' },
  ];

  it('steps through visits in time order and clamps at the ends', () => {
    assert.equal(stepVisit(visits, null, 1), 'early');
    assert.equal(stepVisit(visits, 'early', 1), 'later');
    assert.equal(stepVisit(visits, 'later', 1), 'tied-a');
    assert.equal(stepVisit(visits, 'tied-a', 1), 'tied-b');
    assert.equal(stepVisit(visits, 'tied-b', 1), 'tied-b');
    assert.equal(stepVisit(visits, null, -1), 'tied-b');
    assert.equal(stepVisit(visits, 'early', -1), 'early');
    assert.equal(stepVisit([], null, 1), null);
  });
});

const WINDOW_GRANTS = ['chart.view', 'note.view', 'schedule.view', 'patient.view'];

describe('break glass offer', () => {
  it('offers break glass when the missing permission is granted, the user can break glass, and a patient is selected', () => {
    for (const missing of WINDOW_GRANTS) {
      assert.equal(breakGlassOffered(missing, WINDOW_GRANTS, true, 'patient-1'), true);
    }
  });

  it('does not offer break glass when can_break_glass is false', () => {
    assert.equal(breakGlassOffered('chart.view', WINDOW_GRANTS, false, 'patient-1'), false);
  });

  it('does not offer break glass when no patient is selected', () => {
    assert.equal(breakGlassOffered('chart.view', WINDOW_GRANTS, true, null), false);
    assert.equal(breakGlassOffered('chart.view', WINDOW_GRANTS, true, undefined), false);
    assert.equal(breakGlassOffered('chart.view', WINDOW_GRANTS, true, ''), false);
  });

  it('does not offer break glass when the grant list omits the missing permission', () => {
    assert.equal(breakGlassOffered('chart.view', ['note.view'], true, 'patient-1'), false);
  });

  it('does not offer break glass for a permission outside the grant list', () => {
    assert.equal(breakGlassOffered('schedule.flow', WINDOW_GRANTS, true, 'patient-1'), false);
    assert.equal(breakGlassOffered('money.adjust', WINDOW_GRANTS, true, 'patient-1'), false);
  });

  it('offers a permission only when the supplied grant list contains it', () => {
    assert.equal(breakGlassOffered('invented.view', ['invented.view'], true, 'patient-1'), true);
    assert.equal(breakGlassOffered('chart.view', ['invented.view'], true, 'patient-1'), false);
  });

  it('adds grant permissions only for a patient with an open window', () => {
    const held = ['breakglass.use', 'schedule.view'];
    assert.deepEqual(permissionsForPatient(held, WINDOW_GRANTS, ['patient-1'], 'patient-1'), [
      'breakglass.use',
      'schedule.view',
      'chart.view',
      'note.view',
      'patient.view',
    ]);
    assert.deepEqual(permissionsForPatient(held, WINDOW_GRANTS, ['patient-1'], 'other'), [...held]);
    assert.deepEqual(permissionsForPatient(held, WINDOW_GRANTS, [], 'patient-1'), [...held]);
    assert.deepEqual(permissionsForPatient(held, WINDOW_GRANTS, ['patient-1'], null), [...held]);
    assert.deepEqual(permissionsForPatient(held, WINDOW_GRANTS, ['patient-1'], ''), [...held]);
  });

  it('builds reason choices from the supplied codes', () => {
    assert.deepEqual(reasonChoices(['patient_on_phone', 'other']), [
      { id: 'patient_on_phone', label: 'Patient On Phone', glyph: 'lock', key: 'p' },
      { id: 'other', label: 'Other', glyph: 'lock', key: 'o' },
    ]);
    const shared = reasonChoices(['patient_on_phone', 'plan_review']);
    assert.equal(shared[0]?.key, 'p');
    assert.equal(shared[1]?.label, 'Plan Review');
    assert.equal(shared[1]?.key, undefined);
  });

  it('adds a break glass row on a denied screen only from the context grant list', () => {
    const registry: Registry = {
      jump: entry('j', 'Jump', { run: 'open_chart', permission: 'invented.view' }),
    };
    const offered = pressMenu(
      openRoot(),
      'j',
      registry,
      context([], {}, { breakGlassGrants: ['invented.view'], patientId: 'patient-1', canBreakGlass: true }),
      handlers(),
    );
    const offeredMenu = menu(offered?.overlay ?? { type: 'closed' });
    assert.equal(offeredMenu.denied, 'invented.view');
    const offeredScreen = menuScreen(registry, offeredMenu, context([], {}, { breakGlassGrants: ['invented.view'], patientId: 'patient-1', canBreakGlass: true }), handlers(), 'Schedule');
    const row = offeredScreen.rows.find((item) => item.id === BREAK_GLASS_ROW_ID);
    assert.equal(row?.label, 'Break glass');
    assert.equal(row?.key, 'b');
    assert.equal(row?.dimmed, false);
    const pressed = pressMenu(
      offeredMenu,
      'b',
      registry,
      context([], {}, { breakGlassGrants: ['invented.view'], patientId: 'patient-1', canBreakGlass: true }),
      handlers(),
    );
    assert.equal(pressed?.run, BREAK_GLASS_RUN);
    const chosen = activateRow(
      offeredMenu,
      BREAK_GLASS_ROW_ID,
      registry,
      context([], {}, { breakGlassGrants: ['invented.view'], patientId: 'patient-1', canBreakGlass: true }),
      handlers(),
    );
    assert.equal(chosen.run, BREAK_GLASS_RUN);

    const withheld = pressMenu(
      openRoot(),
      'j',
      registry,
      context([], {}, { breakGlassGrants: WINDOW_GRANTS, patientId: 'patient-1', canBreakGlass: true }),
      handlers(),
    );
    const withheldMenu = menu(withheld?.overlay ?? { type: 'closed' });
    const withheldScreen = menuScreen(
      registry,
      withheldMenu,
      context([], {}, { breakGlassGrants: WINDOW_GRANTS, patientId: 'patient-1', canBreakGlass: true }),
      handlers(),
      'Schedule',
    );
    assert.equal(
      withheldScreen.rows.some((item) => item.id === BREAK_GLASS_ROW_ID),
      false,
    );
  });

  it('adds a break glass row when chart is denied for the selected patient and b starts it', () => {
    const ctx: MenuContext = {
      permissions: [],
      canBreakGlass: true,
      breakGlassGrants: WINDOW_GRANTS,
      patientId: 'patient-1',
      screen: 'schedule', selection: 'visit-1', current: dmitri,
      holders: { 'chart.view': ['Dentist'] },
    };
    const opened = pressMenu(openRoot(), 'g', scheduleRegistry, ctx, scheduleNoops());
    const chart = pressMenu(menu(opened?.overlay ?? { type: 'closed' }), 'c', scheduleRegistry, ctx, scheduleNoops());
    const overlay = menu(chart?.overlay ?? { type: 'closed' });
    assert.equal(overlay.denied, 'chart.view');
    assert.equal(chart?.run, null);
    const screen = menuScreen(scheduleRegistry, overlay, ctx, scheduleNoops(), scheduleRootTitle);
    const row = screen.rows.find((item) => item.id === BREAK_GLASS_ROW_ID);
    assert.equal(row?.label, 'Break glass');
    assert.equal(row?.key, 'b');
    assert.equal(screen.rows.find((item) => item.id === 'goto.chart')?.dimmed, true);
    assert.equal(screen.denied, deniedMessage('chart.view', ['Dentist']));
    const pressed = pressMenu(overlay, 'b', scheduleRegistry, ctx, scheduleNoops());
    assert.equal(pressed?.run, BREAK_GLASS_RUN);
    const typed = pressMenu(overlay, 'x', scheduleRegistry, ctx, scheduleNoops());
    const filtered = menuScreen(
      scheduleRegistry,
      menu(typed?.overlay ?? { type: 'closed' }),
      ctx,
      scheduleNoops(),
      scheduleRootTitle,
    );
    assert.equal(
      filtered.rows.some((item) => item.id === BREAK_GLASS_ROW_ID),
      false,
    );
  });

  it('does not add a break glass row when can_break_glass is false', () => {
    const ctx: MenuContext = {
      permissions: ['breakglass.use'],
      canBreakGlass: false,
      breakGlassGrants: WINDOW_GRANTS,
      patientId: 'patient-1',
      screen: 'schedule', selection: 'visit-1', current: dmitri,
    };
    const opened = pressMenu(openRoot(), 'g', scheduleRegistry, ctx, scheduleNoops());
    const chart = pressMenu(menu(opened?.overlay ?? { type: 'closed' }), 'c', scheduleRegistry, ctx, scheduleNoops());
    const screen = menuScreen(
      scheduleRegistry,
      menu(chart?.overlay ?? { type: 'closed' }),
      ctx,
      scheduleNoops(),
      scheduleRootTitle,
    );
    assert.equal(screen.rows.some((item) => item.id === BREAK_GLASS_ROW_ID), false);
  });

  it('does not add a break glass row when the denied permission is outside the grant list', () => {
    const ctx: MenuContext = {
      permissions: ['schedule.book'],
      canBreakGlass: true,
      breakGlassGrants: WINDOW_GRANTS,
      patientId: 'patient-1',
      screen: 'schedule', selection: 'visit-1', current: dmitri,
      allowedActions: ['arrive'],
    };
    const opened = pressMenu(openRoot(), 'a', scheduleRegistry, ctx, scheduleNoops());
    const arrive = pressMenu(menu(opened?.overlay ?? { type: 'closed' }), 'r', scheduleRegistry, ctx, scheduleNoops());
    const overlay = menu(arrive?.overlay ?? { type: 'closed' });
    assert.equal(overlay.denied, 'schedule.flow');
    const screen = menuScreen(scheduleRegistry, overlay, ctx, scheduleNoops(), scheduleRootTitle);
    assert.equal(
      screen.rows.some((item) => item.id === BREAK_GLASS_ROW_ID),
      false,
    );
  });

  it('dims chart until the user holds chart.view and runs it once the window grants chart.view', () => {
    const locked = rows(
      scheduleRegistry,
      'goto',
      { permissions: ['breakglass.use'], screen: 'schedule', selection: 'visit-1', current: dmitri },
      scheduleNoops(),
    );
    const chart = locked.find((row) => row.id === 'goto.chart');
    assert.equal(chart?.dimmed, true);
    assert.equal(chart?.permission, 'chart.view');
    const open = rows(
      scheduleRegistry,
      'goto',
      { permissions: ['chart.view'], screen: 'schedule', selection: 'visit-1', current: dmitri },
      scheduleNoops(),
    );
    assert.equal(open.find((row) => row.id === 'goto.chart')?.dimmed, false);
    const granted = permissionsForPatient(['breakglass.use'], WINDOW_GRANTS, ['patient-1'], 'patient-1');
    const ctx: MenuContext = {
      permissions: granted,
      breakGlassGrants: WINDOW_GRANTS,
      patientId: 'patient-1',
      screen: 'schedule', selection: 'visit-1', current: dmitri,
    };
    const opened = pressMenu(openRoot(), 'g', scheduleRegistry, ctx, scheduleNoops());
    const run = pressMenu(menu(opened?.overlay ?? { type: 'closed' }), 'c', scheduleRegistry, ctx, scheduleNoops());
    assert.equal(run?.run, 'open_patient_chart');
    assert.equal(run?.overlay.type, 'closed');
  });
});

describe('disabled rows', () => {
  const registry: Registry = {
    seat: entry('s', 'Seat', { run: 'open_chart', disabled: 'selection:appointment' }),
    arrive: entry('r', 'Arrive', { run: 'open_chart' }),
    cancel: entry('x', 'Cancel', { run: 'open_chart', disabled: 'selection:appointment', reason: 'Already cancelled' }),
    move: entry('m', 'Move', { run: 'open_chart', disabled: 'never' }),
  };

  it('keeps a disabled row listed with its reason and lets an enabled row through', () => {
    const listed = rows(registry, '', context(), handlers());
    assert.deepEqual(
      listed.map((row) => [row.id, row.disabled === true, row.reason]),
      [
        ['seat', true, 'Not available now'],
        ['arrive', false, undefined],
        ['cancel', true, 'Already cancelled'],
        ['move', false, undefined],
      ],
    );
  });

  it('shows a disabled row dimmed and marked on the menu screen', () => {
    const screen = menuScreen(registry, openRoot(), context(), handlers(), 'Schedule');
    const seat = screen.rows.find((row) => row.id === 'seat');
    assert.equal(seat?.disabled, true);
    assert.equal(seat?.dimmed, true);
    assert.equal(seat?.reason, 'Not available now');
    assert.equal(screen.rows.find((row) => row.id === 'arrive')?.disabled, undefined);
  });

  it('starts the highlight on the first enabled row and skips disabled rows with the arrow keys', () => {
    const highlighted = (overlay: MenuOverlay) =>
      menuScreen(registry, overlay, context(), handlers(), 'Schedule').rows.find((row) => row.highlighted)?.id;
    const start = openRoot();
    assert.equal(highlighted(start), 'arrive');
    const down = menu(pressMenu(start, 'ArrowDown', registry, context(), handlers())?.overlay ?? { type: 'closed' });
    assert.equal(highlighted(down), 'move');
    const wrapped = menu(pressMenu(down, 'ArrowDown', registry, context(), handlers())?.overlay ?? { type: 'closed' });
    assert.equal(highlighted(wrapped), 'arrive');
    const up = menu(pressMenu(wrapped, 'ArrowUp', registry, context(), handlers())?.overlay ?? { type: 'closed' });
    assert.equal(highlighted(up), 'move');
  });

  it('runs the highlighted enabled row on enter, never the disabled row above it', () => {
    const action = pressMenu(openRoot(), 'Enter', registry, context(), handlers());
    assert.deepEqual(action, { overlay: { type: 'closed' }, run: 'open_chart', route: 'arrive' });
  });

  it('ignores the letter of a disabled row and starts no filter', () => {
    const action = pressMenu(openRoot(), 's', registry, context(), handlers());
    assert.equal(action?.run, null);
    assert.deepEqual(action?.overlay, openRoot());
    const enabled = pressMenu(openRoot(), 'r', registry, context(), handlers());
    assert.equal(enabled?.run, 'open_chart');
  });

  it('does nothing on enter when every row is disabled', () => {
    const only: Registry = { seat: registry.seat as Entry };
    const screen = menuScreen(only, openRoot(), context(), handlers(), 'Schedule');
    assert.equal(screen.rows.some((row) => row.highlighted), false);
    const action = pressMenu(openRoot(), 'Enter', only, context(), handlers());
    assert.deepEqual(action, { overlay: openRoot(), run: null });
  });

  describe('permission-dimmed rows', () => {
    const gated: Registry = {
      chart: entry('c', 'Chart', { run: 'open_chart', permission: 'chart.view' }),
      book: entry('b', 'Book appointment', { run: 'reschedule_appointment' }),
      predet: entry('e', 'Predetermination', { run: 'open_chart', permission: 'chart.view' }),
      details: entry('d', 'Details', { run: 'complete_procedure' }),
    };
    const holders = { 'chart.view': ['Dentist', 'Hygienist'] };
    const highlighted = (reg: Registry, overlay: MenuOverlay, ctx = context([], holders)) =>
      menuScreen(reg, overlay, ctx, handlers(), 'Schedule').rows.find((row) => row.highlighted)?.id;

    it('starts the highlight on the first row that can act and skips dimmed rows in both arrow directions with wrap', () => {
      const start = openRoot();
      assert.equal(highlighted(gated, start), 'book');
      const down = menu(pressMenu(start, 'ArrowDown', gated, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(gated, down), 'details');
      const wrapped = menu(pressMenu(down, 'ArrowDown', gated, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(gated, wrapped), 'book');
      const up = menu(pressMenu(wrapped, 'ArrowUp', gated, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(gated, up), 'details');
      const upAgain = menu(pressMenu(up, 'ArrowUp', gated, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(gated, upAgain), 'book');
    });

    it('runs the highlighted enabled row on enter rather than a dimmed first row', () => {
      const action = pressMenu(openRoot(), 'Enter', gated, context([], holders), handlers());
      assert.deepEqual(action, { overlay: { type: 'closed' }, run: 'reschedule_appointment', route: 'book' });
    });

    it('sets the denial on the overlay when a dimmed row key is pressed and leaves the menu open', () => {
      const action = pressMenu(openRoot(), 'c', gated, context([], holders), handlers());
      assert.equal(action?.run, null);
      const next = menu(action?.overlay ?? { type: 'closed' });
      assert.equal(next.denied, 'chart.view');
      const screen = menuScreen(gated, next, context([], holders), handlers(), 'Schedule');
      assert.equal(screen.denied, 'Needs chart.view. Dentist or Hygienist can do this.');
    });

    it('highlights no row and ignores enter when every row is dimmed', () => {
      const allDimmed: Registry = {
        chart: gated.chart as Entry,
        predet: gated.predet as Entry,
      };
      const start = openRoot();
      assert.equal(highlighted(allDimmed, start), undefined);
      const action = pressMenu(start, 'Enter', allDimmed, context([], holders), handlers());
      assert.deepEqual(action, { overlay: start, run: null });
    });

    it('restores the highlight when a row becomes enabled after ArrowDown in an all-unavailable menu', () => {
      const allDimmed: Registry = {
        chart: gated.chart as Entry,
        predet: gated.predet as Entry,
      };
      const afterDown = menu(
        pressMenu(openRoot(), 'ArrowDown', allDimmed, context([], holders), handlers())?.overlay ?? { type: 'closed' },
      );
      assert.equal(highlighted(allDimmed, afterDown), undefined);
      const granted = context(['chart.view'], holders);
      assert.equal(highlighted(allDimmed, afterDown, granted), 'chart');
      const action = pressMenu(afterDown, 'Enter', allDimmed, granted, handlers());
      assert.deepEqual(action, { overlay: { type: 'closed' }, run: 'open_chart', route: 'chart' });
    });

    it('highlights the enabled row in a menu mixing one dimmed, one disabled and one enabled row', () => {
      const mixed: Registry = {
        chart: entry('c', 'Chart', { run: 'open_chart', permission: 'chart.view' }),
        seat: entry('s', 'Seat', { run: 'open_chart', disabled: 'selection:appointment' }),
        book: entry('b', 'Book appointment', { run: 'reschedule_appointment' }),
      };
      const start = openRoot();
      assert.equal(highlighted(mixed, start), 'book');
      const down = menu(pressMenu(start, 'ArrowDown', mixed, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(mixed, down), 'book');
      const up = menu(pressMenu(down, 'ArrowUp', mixed, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      assert.equal(highlighted(mixed, up), 'book');
      const action = pressMenu(start, 'Enter', mixed, context([], holders), handlers());
      assert.deepEqual(action, { overlay: { type: 'closed' }, run: 'reschedule_appointment', route: 'book' });
    });

    it('keeps dimmed filter hits listed without highlighting them and ignores enter when only dimmed hits match', () => {
      const allDimmed: Registry = {
        chart: entry('c', 'Chart', { run: 'open_chart', permission: 'chart.view' }),
        book: entry('b', 'Book appointment', { run: 'reschedule_appointment' }),
      };
      const typed = menu(pressMenu(openRoot(), 'h', allDimmed, context([], holders), handlers())?.overlay ?? { type: 'closed' });
      const screen = menuScreen(allDimmed, typed, context([], holders), handlers(), 'Schedule');
      assert.deepEqual(
        screen.rows.map((row) => [row.id, row.dimmed, row.highlighted]),
        [['chart', true, false]],
      );
      const enter = pressMenu(typed, 'Enter', allDimmed, context([], holders), handlers());
      assert.deepEqual(enter, { overlay: typed, run: null });
    });

    it('keeps a provider failure row dimmed, highlighted, and pickable on enter', () => {
      const providerReg: Registry = { find: entry('f', 'Find patient', { provider: 'patients' }) };
      const opened = pressMenu(openRoot(), 'f', providerReg, context(), handlers());
      const failed = supplyProviderRows(menu(opened?.overlay ?? { type: 'closed' }), providerFailureRows('find', 'Marisol'));
      const screen = menuScreen(providerReg, failed, context(), handlers(), 'Schedule');
      assert.deepEqual(
        screen.rows.map((row) => [row.id, row.dimmed, row.highlighted]),
        [['find.provider-error', true, true]],
      );
      const action = pressMenu(failed, 'Enter', providerReg, context(), handlers());
      assert.deepEqual(action, { overlay: { type: 'closed' }, run: null, pick: 'find.provider-error' });
    });
  });

  it('omits disabled rows from search and keeps enabled ones', () => {
    assert.deepEqual(
      filter(registry, '', 'e', context(), handlers()).map((hit) => hit.id),
      ['arrive', 'move'],
    );
  });

  it('refuses to summon or activate a disabled row', () => {
    assert.deepEqual(summon(registry, 'seat', context(), handlers()), { type: 'unavailable' });
    assert.deepEqual(summon(registry, 'arrive', context(), handlers()), { type: 'run', name: 'open_chart' });
    assert.deepEqual(activateRow(openRoot(), 'seat', registry, context(), handlers()), {
      overlay: openRoot(),
      run: null,
    });
  });

  it('leaves disabled rows out of the keybinding list', () => {
    assert.deepEqual(
      keybindings(registry, {}, context(), handlers(), 'Schedule').map((item) => item.id),
      ['arrive', 'move'],
    );
  });

  it('flags a disabled guard name that is not registered', () => {
    const broken: Registry = { seat: entry('s', 'Seat', { run: 'open_chart', disabled: 'missing' }) };
    assert.deepEqual(
      lint(broken, handlers(), []).map((error) => [error.code, error.field, error.id]),
      [['unregistered', 'disabled', 'seat']],
    );
  });
});

describe('a row with a second disabled guard', () => {
  const twice: Registry = {
    book: entry('b', 'Book', {
      run: 'open_chart',
      disabled: 'first',
      reason: 'First reason',
      alsoDisabled: 'second',
      alsoReason: 'Second reason',
    }),
  };
  const guards = (first: boolean, second: boolean): Handlers => ({
    run: { open_chart: { fn: () => {} } },
    when: { first: () => first, second: () => second },
    checked: {},
    provider: {},
  });
  const reasonWith = (first: boolean, second: boolean) => {
    const row = rows(twice, '', { permissions: [] }, guards(first, second))[0];
    return [row?.disabled, row?.reason];
  };

  it('gives the first reason when both guards hold, the second when only it holds, and none when neither does', () => {
    assert.deepEqual(reasonWith(true, true), [true, 'First reason']);
    assert.deepEqual(reasonWith(false, true), [true, 'Second reason']);
    assert.deepEqual(reasonWith(true, false), [true, 'First reason']);
    assert.deepEqual(reasonWith(false, false), [undefined, undefined]);
  });

  it('is unavailable to summon while the second guard holds', () => {
    assert.deepEqual(summon(twice, 'book', { permissions: [] }, guards(false, true)), { type: 'unavailable' });
  });

  it('flags a second guard name that is not registered', () => {
    const broken: Registry = { book: entry('b', 'Book', { run: 'open_chart', alsoDisabled: 'missing' }) };
    assert.deepEqual(
      lint(broken, guards(false, false), []).map((error) => [error.code, error.field, error.id]),
      [['unregistered', 'disabled', 'book']],
    );
  });
});

describe('summon guards', () => {
  const tree: Registry = {
    record: entry('r', 'Record', { when: 'selection:appointment' }),
    'record.plan': entry('p', 'Plan'),
    'record.plan.crown': entry('c', 'Crown', { run: 'open_chart' }),
    hidden: entry('h', 'Hidden', { when: 'never' }),
    'hidden.child': entry('c', 'Child', { run: 'open_chart' }),
  };

  it('opens a route when every ancestor passes', () => {
    assert.deepEqual(summon(tree, 'record.plan', context(), handlers()), { type: 'open', menuId: 'record.plan' });
    assert.deepEqual(summon(tree, 'record.plan.crown', context(), handlers()), { type: 'run', name: 'open_chart' });
  });

  it('refuses a route whose parent guard fails even though the route has none', () => {
    assert.deepEqual(summon(tree, 'hidden.child', context(), handlers()), { type: 'unavailable' });
  });

  it('refuses a route whose grandparent guard fails', () => {
    const grand: Registry = { ...tree, 'hidden.child.leaf': entry('l', 'Leaf', { run: 'open_chart' }) };
    assert.deepEqual(summon(grand, 'hidden.child.leaf', context(), handlers()), { type: 'unavailable' });
  });
});

describe('key list cursor', () => {
  it('moves the highlighted index with the arrow keys and wraps', () => {
    const start: KeysOverlay = { type: 'keys', filter: '' };
    const first = pressKeys(start, 'ArrowDown', 3);
    assert.deepEqual(first, { type: 'keys', filter: '', index: 1 });
    const second = pressKeys(first as KeysOverlay, 'ArrowDown', 3);
    const wrapped = pressKeys(second as KeysOverlay, 'ArrowDown', 3);
    assert.deepEqual(wrapped, { type: 'keys', filter: '', index: 0 });
    assert.deepEqual(pressKeys(start, 'ArrowUp', 3), { type: 'keys', filter: '', index: 2 });
  });

  it('starts over at the first row when the filter changes', () => {
    assert.deepEqual(pressKeys({ type: 'keys', filter: 'a', index: 2 }, 'b', 3), { type: 'keys', filter: 'ab' });
  });
});

it('top bar navigation labels use the registry span formatter for both buttons', () => {
  const source = readFileSync(new URL('../DayBook.svelte', import.meta.url), 'utf8');
  const nav = source.split('<div class="nav">')[1].split('</div>')[0];
  assert.deepEqual(
    [...nav.matchAll(/aria-label=\{([^}]+)\}/g)].map((match) => match[1]),
    [
      "spanLabel(scheduleRegistry['goto.previous'].label, span)",
      "spanLabel(scheduleRegistry['goto.next'].label, span)",
    ],
  );
});

it('span labels format exact day and week navigation names and default to day', () => {
  assert.equal(spanLabel(scheduleRegistry['goto.previous'].label, 'day'), 'Previous day');
  assert.equal(spanLabel(scheduleRegistry['goto.next'].label, 'day'), 'Next day');
  assert.equal(spanLabel(scheduleRegistry['goto.previous'].label, 'week'), 'Previous week');
  assert.equal(spanLabel(scheduleRegistry['goto.next'].label, 'week'), 'Next week');
  assert.equal(spanLabel(scheduleRegistry['goto.previous'].label, undefined), 'Previous day');
  assert.equal(spanLabel('Today', 'week'), 'Today');
});

describe('enter has a row', () => {
  const providerRegistry: Registry = { find: entry('f', 'Find patient', { provider: 'patients' }) };
  const found = [
    { value: 'tobias', label: 'Tobias Marchetti' },
    { value: 'ivy', label: 'Ivy Chen' },
  ];

  function findMenu(items: readonly { value: string; label: string }[], typed = ''): MenuOverlay {
    const opened = pressMenu(openRoot(), 'f', providerRegistry, context(), handlers());
    let overlay = supplyProviderRows(menu(opened?.overlay ?? { type: 'closed' }), providerRows('find', items));
    for (const letter of typed) {
      overlay = menu(pressMenu(overlay, letter, providerRegistry, context(), handlers())?.overlay ?? { type: 'closed' });
    }
    return overlay;
  }

  function has(overlay: MenuOverlay): boolean {
    return enterHasRow(overlay, providerRegistry, context(), handlers());
  }

  it('is false for an overlay with no frame', () => {
    assert.equal(has({ type: 'menu', stack: [], confirmId: null, denied: null }), false);
  });

  it('is false while a provider menu has no rows and true once rows are supplied', () => {
    assert.equal(has(findMenu([])), false);
    assert.equal(has(findMenu(found)), true);
  });

  it('is false when the typed filter matches none of the supplied rows and true when it matches one', () => {
    assert.equal(has(findMenu(found, 'zzz')), false);
    assert.equal(has(findMenu(found, 'Ivy')), true);
  });

  it('is false at an input step even though a provider list lies under it', () => {
    assert.equal(has(menu(pushInput(findMenu(found), 'Name'))), false);
  });

  it('is true on a select step with an enabled option and false when every option is disabled', () => {
    const open = [{ id: 'a', label: 'Alpha' }];
    const shut = [
      { id: 'a', label: 'Alpha', disabled: 'closed' },
      { id: 'b', label: 'Beta', disabled: 'closed' },
    ];
    assert.equal(has(pushSelect(openRoot(), open, false)), true);
    assert.equal(has(pushSelect(openRoot(), shut, false)), false);
  });

  it('is true when the first option is disabled but a later one is enabled', () => {
    const options = [
      { id: 'a', label: 'Alpha', disabled: 'closed' },
      { id: 'b', label: 'Beta' },
    ];
    assert.equal(has(pushSelect(openRoot(), options, false)), true);
  });

  it('is true when the highlight index is past the end of the rows', () => {
    const overlay = findMenu(found);
    const frame = overlay.stack[0];
    assert.equal(has({ ...overlay, stack: [{ ...frame, index: 9 }] }), true);
  });
});

describe('Backspace on the only step of a flow', () => {
  const options = [{ id: 'amy', label: 'Amy Hart, DDS', key: '1' }];

  it('closes the overlay and cancels the step when the step was pushed from a working overlay, so nothing is left to take a held key', () => {
    const pushed = pushSelect({ type: 'working' }, options, false, 'Reason');
    const back = pressMenu(pushed, 'Backspace', scheduleRegistry, context(), handlers());
    assert.deepEqual(back?.overlay, { type: 'closed' });
    assert.deepEqual(back?.settle, { type: 'cancel' });
    assert.equal(back?.run, null);
  });

  it('closes the overlay when the step was pushed from a closed overlay', () => {
    const pushed = pushTyped({ type: 'closed' }, 'Name', { kind: 'name' });
    const back = pressMenu(pushed, 'Backspace', scheduleRegistry, context(), handlers());
    assert.deepEqual(back?.overlay, { type: 'closed' });
    assert.deepEqual(back?.settle, { type: 'cancel' });
  });

  it('returns to the menu underneath when the step was pushed over an open menu', () => {
    const open = openRoot();
    const pushed = pushSelect(open, options, false, 'Reason');
    const back = pressMenu(pushed, 'Backspace', scheduleRegistry, context(), handlers());
    assert.deepEqual(back?.overlay, open);
  });
});

describe('offeredRows and offered', () => {
  function deriveOffered(ctx: MenuContext, registered: Handlers, rootTitle = ''): Array<{ id: string; group: string; label: string; path: string[] }> {
    const out: Array<{ id: string; group: string; label: string; path: string[] }> = [];
    const walk = (menuId: string, group: string, path: string[]): void => {
      for (const row of rows(fullRegistry, menuId, ctx, registered)) {
        if (row.disabled === true || row.dimmed === true) continue;
        const entry = fullRegistry[row.id];
        if (row.kind === 'submenu' && entry?.provider === undefined) {
          walk(row.id, row.label, [...path, row.key]);
          continue;
        }
        out.push({ id: row.id, group, label: row.label, path: [...path, row.key] });
      }
    };
    walk('', rootTitle, []);
    return out;
  }

  function fullHandlers(): Handlers {
    const noopRun = new Proxy({}, { get: () => ({ fn: noop }) }) as Readonly<Record<string, { fn: () => void }>>;
    return handlersFor(noopRun, { people: () => [] });
  }

  const HOME_LITERAL: Readonly<Record<'own' | 'acc' | 'it', readonly string[]>> = {
    own: ['find', 'goto.schedule', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.reviews', 'goto.worklists', 'view.privacy', 'dayend.sheet', 'dayend.close', 'dayend.reopen', 'dayend.close_history', 'dayend.month_close', 'reports', 'setup.users', 'setup.sessions', 'setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'setup.fees', 'setup.dhmo_plan', 'setup.provider_network', 'setup.idle_lock', 'setup.referral_sources', 'setup.labs', 'setup.referral_providers', 'setup.policies', 'setup.export', 'setup.api_clients', 'setup.integrations', 'help', 'tasks.open', 'signout'],
    acc: ['find', 'view.privacy', 'dayend.sheet', 'dayend.close_history', 'dayend.month_close', 'reports', 'setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'help', 'signout'],
    it: ['setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'setup.integrations', 'help', 'signout'],
  };

  const HOME_WITH_PATIENT_LITERAL: Readonly<Record<'own' | 'acc' | 'it', readonly string[]>> = {
    own: ['find', 'patient.chart', 'patient.schedule', 'patient.details', 'patient.ledger', 'patient.membership', 'patient.claims', 'patient.estimate', 'patient.merge', 'patient.clear', 'goto.schedule', 'goto.recall', 'goto.waitlist', 'goto.tasks', 'goto.reviews', 'goto.record_bundle', 'goto.worklists', 'view.privacy', 'dayend.sheet', 'dayend.close', 'dayend.reopen', 'dayend.close_history', 'dayend.month_close', 'reports', 'setup.users', 'setup.sessions', 'setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'setup.fees', 'setup.dhmo_plan', 'setup.provider_network', 'setup.idle_lock', 'setup.referral_sources', 'setup.labs', 'setup.referral_providers', 'setup.policies', 'setup.export', 'setup.api_clients', 'setup.integrations', 'help', 'tasks.open', 'signout'],
    acc: ['find', 'patient.details', 'patient.ledger', 'patient.membership', 'patient.clear', 'view.privacy', 'dayend.sheet', 'dayend.close_history', 'dayend.month_close', 'reports', 'setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'help', 'signout'],
    it: ['patient.clear', 'setup.second_factor', 'setup.quick_buttons', 'setup.learn', 'setup.integrations', 'help', 'signout'],
  };

  it('lists exactly the enabled, un-dimmed rows for Owner, Outside accountant and Technical support on home', () => {
    const registered = fullHandlers();
    for (const role of ['own', 'acc', 'it'] as const) {
      const permissions = ROLE_TEMPLATE_PERMISSIONS[role];
      const ctx: MenuContext = { permissions, officePermissions: permissions, screen: 'home', current: null };
      const actual = offeredRows(fullRegistry, scheduleHotkeys, ctx, registered, '');
      const derived = deriveOffered(ctx, registered, '');
      assert.deepEqual(
        actual.map(({ id, group, label, path }) => ({ id, group, label, path })),
        derived,
        role,
      );
      assert.deepEqual(
        actual.map((item) => item.id),
        [...HOME_LITERAL[role]],
        role,
      );

      const withPatient: MenuContext = { ...ctx, current: dmitri };
      const actualWithPatient = offeredRows(fullRegistry, scheduleHotkeys, withPatient, registered, '');
      const derivedWithPatient = deriveOffered(withPatient, registered, '');
      assert.deepEqual(
        actualWithPatient.map(({ id, group, label, path }) => ({ id, group, label, path })),
        derivedWithPatient,
        `${role} with patient`,
      );
      assert.deepEqual(
        actualWithPatient.map((item) => item.id),
        [...HOME_WITH_PATIENT_LITERAL[role]],
        `${role} with patient`,
      );
    }
  });

  it('offered is true exactly when summon would not answer denied, unavailable or unknown', () => {
    const registered = fullHandlers();
    const cases: Array<[string, MenuContext, SummonResult['type'], boolean]> = [
      ['find', { permissions: ['patient.view'], screen: 'home' }, 'open', true],
      ['view.privacy', { permissions: ['patient.view'], screen: 'home' }, 'run', true],
      ['signout', { permissions: [], screen: 'home' }, 'confirm', true],
      ['find', { permissions: [], screen: 'home' }, 'denied', false],
      ['opening', { permissions: ['patient.view'], screen: 'home' }, 'unavailable', false],
      ['view.privacy', { permissions: [], screen: 'home' }, 'unavailable', false],
      ['reports', { permissions: [], screen: 'home' }, 'unavailable', false],
      ['opening', { permissions: ['schedule.view'], screen: 'schedule' }, 'open', true],
      ['no.such.route', { permissions: [], screen: 'home' }, 'unknown', false],
    ];
    for (const [route, ctx, expectedType, expectedOffered] of cases) {
      assert.equal(summon(fullRegistry, route, ctx, registered).type, expectedType, route);
      assert.equal(offered(fullRegistry, route, ctx, registered), expectedOffered, route);
    }
  });

  it('commandMenu.offered matches summon through the attached menu shell', () => {
    let overlay: Overlay = { type: 'closed' };
    let currentCtx: MenuContext = { permissions: ROLE_TEMPLATE_PERMISSIONS.it, officePermissions: ROLE_TEMPLATE_PERMISSIONS.it, screen: 'home' };
    const shell = createMenuShell({
      read: () => overlay,
      write: (next) => {
        overlay = next;
      },
      contribution: () => ({ run: {}, ctx: () => currentCtx }),
      people: { provider: () => [], found: () => null },
      signOut: noop,
      officeId: () => 'o1',
      current: () => null,
      setCurrent: noop,
      privacy: () => false,
      togglePrivacy: noop,
      registerPatient: noop,
      addInsurance: noop,
      verifyCoverage: noop,
      recordPredetermination: noop,
      requestPredetermination: noop,
      bookEmergencyVisit: noop,
      emergencyTypes: () => 1,
      showPatientCard: noop,
      updatePersonDetails: noop,
      setProviderOfRecord: noop,
      setTreatmentFollowUpOwner: noop,
      setRecallPlan: noop,
      setPatientReferral: noop,
      setOutreachStop: noop,
      manageCommunication: noop,
      recordFollowUpCall: noop,
      mergePatient: noop,
      ledgerOpen: () => false,
      ledgerRowActions: () => [],
      ledgerPlanActions: () => null,
      ledgerApplicableCredit: () => null,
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
      daySheetOpen: () => false,
      showDaySheet: noop,
      printDaySheet: noop,
      chooseDaySheetDay: noop,
      reportOpen: () => false,
      reportRowActions: () => [],
      reportDrilled: () => false,
      reportFilterable: () => false,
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
      claimsOpen: () => false,
      claimActions: () => [],
      claimFixable: () => false,
      claimRecoupable: () => false,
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
      reviewsOpen: () => false,
      reviewActions: () => [],
      reviewUndoable: () => false,
      reviewCounts: () => ({ pending: 0, overdue: 0 }),
      showReviews: noop,
      reviewUse: noop,
      flagUse: noop,
      undoReview: noop,
      showUsers: noop,
      showSessions: noop,
      setUpSecondFactor: noop,
      setFee: noop,
      setProviderNetwork: noop,
      setIdleLock: noop,
      showReferralSources: noop,
      showLabs: noop,
      showReferralProviders: noop,
      setPracticePolicies: noop,
      exportPractice: noop,
      setOnlineBookingRule: noop,
      showApiClients: noop,
      showIntegrations: noop,
      showWaitlist: noop,
      showRecordBundle: noop,
      showIntakeRequests: noop,
      estimateOpen: () => false,
      showEstimate: noop,
      printEstimate: noop,
      goodFaithOpen: () => false,
      goodFaithActions: () => [],
      goodFaithGiven: () => false,
      giveGoodFaith: noop,
      printGoodFaith: noop,
    });
    attachMenu(shell);
    try {
      assert.equal(commandMenu.offered('find'), false);
      assert.equal(commandMenu.offered('opening'), false);
      assert.equal(commandMenu.offered('view.privacy'), false);
      assert.equal(commandMenu.offered('signout'), true);
      assert.deepEqual(
        commandMenu.offeredRows().map((item) => item.id),
        [...HOME_LITERAL.it],
      );

      currentCtx = { permissions: ROLE_TEMPLATE_PERMISSIONS.own, officePermissions: ROLE_TEMPLATE_PERMISSIONS.own, screen: 'home' };
      assert.equal(commandMenu.offered('find'), true);
      assert.equal(commandMenu.offered('opening'), false);
      assert.equal(commandMenu.offered('view.privacy'), true);
      assert.deepEqual(
        commandMenu.offeredRows().map((item) => item.id),
        [...HOME_LITERAL.own],
      );

      currentCtx = { permissions: ROLE_TEMPLATE_PERMISSIONS.fd, officePermissions: ROLE_TEMPLATE_PERMISSIONS.fd, screen: 'schedule' };
      assert.equal(commandMenu.offered('find'), true);
      assert.equal(commandMenu.offered('opening'), true);
      assert.equal(commandMenu.offered('view.privacy'), true);
      assert.equal(commandMenu.offered('view.density'), true);
    } finally {
      attachMenu(null);
    }
  });
});

describe('mergePracticeOverlay', () => {
  const base: Registry = {
    find: entry('f', 'Find patient', { run: 'open_chart' }),
    goto: entry('g', 'Go to'),
    'goto.today': entry('t', 'Today', { run: 'open_chart' }),
    'goto.recall': entry('r', 'Recall list', { run: 'reschedule_appointment', permission: 'schedule.book' }),
    'goto.office': entry('o', 'Office', { run: 'open_chart' }),
    'goto.shortcut': entry('s', 'Jump', { target: 'goto.today' }),
    complete: entry('c', 'Complete', { run: 'complete_procedure', confirm: true, permission: 'chart.edit' }),
    help: entry('?', 'Help', { run: 'open_chart' }),
  };

  it('returns the base registry untouched when overlay is null or undefined', () => {
    const nullResult = mergePracticeOverlay(base, null, handlers(), { '/': 'find' });
    assert.equal(nullResult.registry, base);
    assert.equal(nullResult.applied, false);
    assert.deepEqual(nullResult.errors, []);

    const undefResult = mergePracticeOverlay(base, undefined, handlers(), { '/': 'find' });
    assert.equal(undefResult.registry, base);
    assert.equal(undefResult.applied, false);
    assert.deepEqual(undefResult.errors, []);
  });

  it('replaces only provided allowed fields while preserving exact row position', () => {
    const result = mergePracticeOverlay(
      base,
      {
        'goto.recall': {
          label: 'Recall Queue',
          title: 'Practice Recall Queue',
          description: 'Open recall list',
          key: 'q',
          glyph: 'calendar',
          favorite: true,
        },
        'goto.shortcut': { target: 'goto.recall' },
      },
      handlers(),
      { '/': 'find' },
    );
    assert.equal(result.applied, true);
    assert.deepEqual(result.errors, []);
    assert.deepEqual(Object.keys(result.registry), Object.keys(base));
    const recall = result.registry['goto.recall'];
    assert.equal(recall?.label, 'Recall Queue');
    assert.equal(recall?.title, 'Practice Recall Queue');
    assert.equal(recall?.description, 'Open recall list');
    assert.equal(recall?.key, 'q');
    assert.equal(recall?.glyph, 'calendar');
    assert.equal(recall?.favorite, true);
    assert.equal(recall?.run, 'reschedule_appointment');
    assert.equal(recall?.permission, 'schedule.book');
    assert.equal(result.registry['goto.shortcut']?.target, 'goto.recall');
  });

  it('appends new link ids at the end of their parent menu with default glyph go', () => {
    const result = mergePracticeOverlay(
      base,
      {
        'goto.fast_recall': {
          key: 'w',
          label: 'Quick Recall',
          target: 'goto.recall',
          description: 'Shortcut to recall',
          favorite: true,
        },
      },
      handlers(),
      { '/': 'find' },
    );
    assert.equal(result.applied, true);
    assert.deepEqual(result.errors, []);
    assert.deepEqual(Object.keys(result.registry), [...Object.keys(base), 'goto.fast_recall']);
    const added = result.registry['goto.fast_recall'];
    assert.equal(added?.glyph, 'go');
    assert.equal(added?.target, 'goto.recall');
    assert.equal(added?.favorite, true);

    const listed = rows(result.registry, 'goto', context(['schedule.book']), handlers());
    assert.deepEqual(
      listed.map((row) => row.id),
      ['goto.today', 'goto.recall', 'goto.office', 'goto.shortcut', 'goto.fast_recall'],
    );
    assert.equal(listed[listed.length - 1]?.favorite, true);
    assert.deepEqual(summon(result.registry, 'goto.fast_recall', context(['schedule.book']), handlers()), {
      type: 'open',
      target: 'goto.recall',
    });
  });

  it('hiding a row removes it from rows, filter, offeredRows, keybindings, summon and frees its key', () => {
    const result = mergePracticeOverlay(
      base,
      {
        'goto.office': { hidden: true },
        'goto.fast_today': { key: 'o', label: 'Fast Today', target: 'goto.today' },
      },
      handlers(),
      { '/': 'find' },
    );
    assert.equal(result.applied, true);
    assert.deepEqual(result.errors, []);

    const ctx = context(['schedule.book', 'chart.edit']);
    const gotoRows = rows(result.registry, 'goto', ctx, handlers());
    assert.equal(gotoRows.some((row) => row.id === 'goto.office'), false);
    assert.equal(gotoRows.some((row) => row.id === 'goto.fast_today' && row.key === 'o'), true);
    assert.deepEqual(filter(result.registry, '', 'Office', ctx, handlers()), []);
    assert.equal(
      offeredRows(result.registry, { '/': 'find' }, ctx, handlers(), 'Schedule').some((item) => item.id === 'goto.office'),
      false,
    );
    assert.equal(
      keybindings(result.registry, { '/': 'find' }, ctx, handlers(), 'Schedule').some((item) => item.id === 'goto.office'),
      false,
    );
    assert.deepEqual(summon(result.registry, 'goto.office', ctx, handlers()), { type: 'unavailable' });
    assert.equal(offered(result.registry, 'goto.office', ctx, handlers()), false);

    const openedGoto: MenuOverlay = {
      type: 'menu',
      stack: [
        { menuId: '', filter: '', index: 0 },
        { menuId: 'goto', filter: '', index: 0 },
      ],
      confirmId: null,
      denied: null,
    };
    const pressed = pressMenu(openedGoto, 'o', result.registry, ctx, handlers());
    assert.equal(pressed?.run, 'open_chart');
    assert.equal(pressed?.route, 'goto.today');
  });

  it('hiding a parent submenu hides its descendants from rows, filter and summon', () => {
    const result = mergePracticeOverlay(base, { goto: { hidden: true } }, handlers());
    assert.equal(result.applied, true);
    const ctx = context(['schedule.book']);
    assert.equal(rows(result.registry, '', ctx, handlers()).some((row) => row.id === 'goto'), false);
    assert.deepEqual(filter(result.registry, '', 'Today', ctx, handlers()), []);
    assert.deepEqual(summon(result.registry, 'goto.today', ctx, handlers()), { type: 'unavailable' });
  });

  it('sets favorite on Row and MenuRowView', () => {
    const result = mergePracticeOverlay(base, { 'goto.today': { favorite: true } }, handlers());
    assert.equal(result.applied, true);
    const ctx = context(['schedule.book']);
    const listed = rows(result.registry, 'goto', ctx, handlers());
    const todayRow = listed.find((row) => row.id === 'goto.today');
    assert.equal(todayRow?.favorite, true);
    const officeRow = listed.find((row) => row.id === 'goto.office');
    assert.equal(officeRow?.favorite, undefined);

    const screen = menuScreen(
      result.registry,
      { type: 'menu', stack: [{ menuId: 'goto', filter: '', index: 0 }], confirmId: null, denied: null },
      ctx,
      handlers(),
      'Schedule',
    );
    assert.equal(screen.rows.find((row) => row.id === 'goto.today')?.favorite, true);
    assert.equal(screen.rows.find((row) => row.id === 'goto.office')?.favorite, undefined);
  });

  it('refuses every disallowed field change and ignores the entire overlay as a whole', () => {
    const forbiddenFields: ReadonlyArray<[string, Record<string, unknown>]> = [
      ['run', { run: 'open_chart' }],
      ['permission', { permission: 'patient.view' }],
      ['alsoNeeds', { alsoNeeds: ['patient.view'] }],
      ['needsAtOffice', { needsAtOffice: ['schedule.view'] }],
      ['confirm', { confirm: false }],
      ['when', { when: 'never' }],
      ['checked', { checked: 'view:operatory' }],
      ['disabled', { disabled: 'never' }],
      ['alsoDisabled', { alsoDisabled: 'never' }],
      ['reason', { reason: 'Changed' }],
      ['alsoReason', { alsoReason: 'Changed' }],
      ['provider', { provider: 'patients' }],
      ['unknownField', { unknownField: 'nope' }],
    ];
    for (const [field, badPatch] of forbiddenFields) {
      const result = mergePracticeOverlay(
        base,
        {
          'goto.today': { label: 'Should Not Apply' },
          complete: badPatch,
        },
        handlers(),
      );
      assert.equal(result.applied, false, `expected rejection for ${field}`);
      assert.equal(result.registry, base, `expected base registry unchanged for ${field}`);
      assert.equal(result.registry['goto.today']?.label, 'Today');
      assert.equal(result.errors[0]?.code, 'disallowed-field');
      assert.equal(result.errors[0]?.field, field);
    }
  });

  it('refuses non-object overlays, non-object entries, non-link additions, link conversions and invalid field types', () => {
    for (const bad of [[], 'text', 42, true]) {
      const result = mergePracticeOverlay(base, bad, handlers());
      assert.equal(result.applied, false);
      assert.equal(result.registry, base);
      assert.equal(result.errors[0]?.code, 'invalid-overlay');
    }

    const badEntry = mergePracticeOverlay(base, { 'goto.today': 'not-an-object' }, handlers());
    assert.equal(badEntry.applied, false);
    assert.equal(badEntry.errors[0]?.code, 'invalid-entry');

    const newAction = mergePracticeOverlay(
      base,
      { 'goto.custom': { key: 'z', label: 'Custom', run: 'open_chart' } },
      handlers(),
    );
    assert.equal(newAction.applied, false);
    assert.equal(newAction.registry, base);
    assert.equal(newAction.errors.some((error) => error.code === 'disallowed-field'), true);

    const newSubmenu = mergePracticeOverlay(
      base,
      { 'goto.custom': { key: 'z', label: 'Custom' } },
      handlers(),
    );
    assert.equal(newSubmenu.applied, false);
    assert.equal(newSubmenu.registry, base);
    assert.equal(newSubmenu.errors[0]?.code, 'new-entry-must-be-link');

    const convertAction = mergePracticeOverlay(
      base,
      { 'goto.today': { target: 'goto.recall' } },
      handlers(),
    );
    assert.equal(convertAction.applied, false);
    assert.equal(convertAction.registry, base);
    assert.equal(convertAction.errors[0]?.code, 'cannot-convert-to-link');

    const convertSubmenu = mergePracticeOverlay(
      base,
      { goto: { target: 'help' } },
      handlers(),
    );
    assert.equal(convertSubmenu.applied, false);
    assert.equal(convertSubmenu.errors[0]?.code, 'cannot-convert-to-link');

    const badKey = mergePracticeOverlay(base, { 'goto.today': { key: 'ab' } }, handlers());
    assert.equal(badKey.applied, false);
    assert.equal(badKey.errors[0]?.code, 'invalid-field');

    const badHidden = mergePracticeOverlay(base, { 'goto.today': { hidden: 'yes' } }, handlers());
    assert.equal(badHidden.applied, false);
    assert.equal(badHidden.errors[0]?.code, 'invalid-field');
  });

  it('ignores the entire overlay when lint fails and reports the exact LintError', () => {
    const dupKey = mergePracticeOverlay(
      base,
      {
        'goto.today': { label: 'Should Not Apply' },
        'goto.office': { key: 't' },
      },
      handlers(),
    );
    assert.equal(dupKey.applied, false);
    assert.equal(dupKey.registry, base);
    assert.equal(dupKey.errors[0]?.code, 'duplicate-key');

    const missingTarget = mergePracticeOverlay(
      base,
      {
        'goto.today': { label: 'Should Not Apply' },
        'goto.broken': { key: 'b', label: 'Broken', target: 'goto.does_not_exist' },
      },
      handlers(),
    );
    assert.equal(missingTarget.applied, false);
    assert.equal(missingTarget.registry, base);
    assert.equal(missingTarget.errors[0]?.code, 'missing-target');

    const missingParent = mergePracticeOverlay(
      base,
      {
        'goto.today': { label: 'Should Not Apply' },
        'missing.link': { key: 'b', label: 'Orphan', target: 'goto.today' },
      },
      handlers(),
    );
    assert.equal(missingParent.applied, false);
    assert.equal(missingParent.registry, base);
    assert.equal(missingParent.errors[0]?.code, 'missing-parent');

    const badVerb = mergePracticeOverlay(
      base,
      {
        find: { key: 'z' },
      },
      handlers(),
    );
    assert.equal(badVerb.applied, false);
    assert.equal(badVerb.registry, base);
    assert.equal(badVerb.errors[0]?.code, 'verb-letter');
  });

  it('lintHandlers passes full registry lint for real overlays', () => {
    const result = mergePracticeOverlay(
      fullRegistry,
      {
        'goto.today': { label: 'Jump to Today', favorite: true },
        'goto.office': { hidden: true },
        'goto.quick_recall': { key: 'o', label: 'Quick Recall', target: 'goto.recall' },
      },
      lintHandlers(),
      scheduleHotkeys,
    );
    assert.equal(result.applied, true);
    assert.deepEqual(result.errors, []);
    assert.equal(result.registry['goto.today']?.label, 'Jump to Today');
    assert.equal(result.registry['goto.office']?.hidden, true);
    assert.equal(result.registry['goto.quick_recall']?.target, 'goto.recall');
  });

  it('rejects __proto__, prototype and constructor keys in any segment without mutating prototypes', () => {
    const payloads: unknown[] = [
      JSON.parse('{"goto.today":{"label":"No"},"__proto__":{"key":"z","label":"Bad","target":"help"}}'),
      JSON.parse('{"goto.today":{"label":"No"},"goto.__proto__":{"key":"z","label":"Bad","target":"help"}}'),
      { 'goto.today': { label: 'No' }, prototype: { key: 'z', label: 'Bad', target: 'help' } },
      { 'goto.today': { label: 'No' }, 'goto.prototype': { key: 'z', label: 'Bad', target: 'help' } },
      { 'goto.today': { label: 'No' }, constructor: { key: 'z', label: 'Bad', target: 'help' } },
      { 'goto.today': { label: 'No' }, 'goto.constructor': { key: 'z', label: 'Bad', target: 'help' } },
    ];
    for (const payload of payloads) {
      const result = mergePracticeOverlay(base, payload, handlers());
      assert.equal(result.applied, false);
      assert.equal(result.registry, base);
      assert.equal(result.errors[0]?.code, 'invalid-entry');
      assert.equal(Object.getPrototypeOf(result.registry), Object.prototype);
      assert.equal('polluted' in ({} as Record<string, unknown>), false);
    }

    const toStringId = mergePracticeOverlay(
      base,
      { 'goto.toString': { key: 'z', label: 'To string link', target: 'help' } },
      handlers(),
    );
    assert.equal(toStringId.applied, true);
    assert.deepEqual(toStringId.errors, []);
  });

  it('rejects links targeting a hidden row or a child of a hidden submenu', () => {
    const directHidden = mergePracticeOverlay(
      base,
      {
        'goto.office': { hidden: true },
        'goto.jump_office': { key: 'w', label: 'Jump Office', target: 'goto.office' },
      },
      handlers(),
    );
    assert.equal(directHidden.applied, false);
    assert.equal(directHidden.registry, base);
    assert.equal(directHidden.errors[0]?.code, 'missing-target');

    const ancestorHidden = mergePracticeOverlay(
      base,
      {
        goto: { hidden: true },
        quick_today: { key: 'w', label: 'Quick Today', target: 'goto.today' },
      },
      handlers(),
    );
    assert.equal(ancestorHidden.applied, false);
    assert.equal(ancestorHidden.registry, base);
    assert.equal(ancestorHidden.errors[0]?.code, 'missing-target');
  });

  it('catches case-insensitive duplicate keys within the same menu', () => {
    const upperCollision = mergePracticeOverlay(
      base,
      {
        'goto.today': { label: 'Should Not Apply' },
        'goto.office': { key: 'T' },
      },
      handlers(),
    );
    assert.equal(upperCollision.applied, false);
    assert.equal(upperCollision.registry, base);
    assert.equal(upperCollision.errors[0]?.code, 'duplicate-key');
    assert.deepEqual(upperCollision.errors[0]?.ids, ['goto.today', 'goto.office']);
  });

  it('rejects new entries whose parent exists but is not a submenu', () => {
    const underAction = mergePracticeOverlay(
      base,
      {
        'goto.today.sub': { key: 'z', label: 'Under Action', target: 'help' },
      },
      handlers(),
    );
    assert.equal(underAction.applied, false);
    assert.equal(underAction.registry, base);
    assert.equal(underAction.errors[0]?.code, 'missing-parent');

    const underLink = mergePracticeOverlay(
      base,
      {
        'goto.shortcut.sub': { key: 'z', label: 'Under Link', target: 'help' },
      },
      handlers(),
    );
    assert.equal(underLink.applied, false);
    assert.equal(underLink.registry, base);
    assert.equal(underLink.errors[0]?.code, 'missing-parent');
  });

  it('applies and trims aliases on existing entries and new link entries and clears them with an empty array', () => {
    const withBaseAlias: Registry = {
      ...base,
      'goto.recall': entry('r', 'Recall list', {
        aliases: ['recare'],
        run: 'reschedule_appointment',
        permission: 'schedule.book',
      }),
    };
    const merged = mergePracticeOverlay(
      withBaseAlias,
      {
        'goto.recall': { aliases: ['  continuing care  ', 'hygiene queue'] },
        'goto.quick_recall': {
          key: 'w',
          label: 'Quick Recall',
          target: 'goto.recall',
          aliases: ['  prophy list '],
        },
      },
      handlers(),
      { '/': 'find' },
    );
    assert.equal(merged.applied, true);
    assert.deepEqual(merged.errors, []);
    assert.deepEqual(merged.registry['goto.recall']?.aliases, ['continuing care', 'hygiene queue']);
    assert.deepEqual(merged.registry['goto.quick_recall']?.aliases, ['prophy list']);
    const ctx = context(['schedule.book']);
    assert.deepEqual(
      filter(merged.registry, '', 'hygiene queue', ctx, handlers()).map((hit) => hit.id),
      ['goto.recall'],
    );
    assert.deepEqual(
      filter(merged.registry, '', 'prophy list', ctx, handlers()).map((hit) => hit.id),
      ['goto.quick_recall'],
    );
    assert.deepEqual(filter(merged.registry, '', 'recare', ctx, handlers()), []);

    const cleared = mergePracticeOverlay(
      withBaseAlias,
      { 'goto.recall': { aliases: [] } },
      handlers(),
      { '/': 'find' },
    );
    assert.equal(cleared.applied, true);
    assert.deepEqual(cleared.registry['goto.recall']?.aliases, []);
    assert.deepEqual(filter(cleared.registry, '', 'recare', ctx, handlers()), []);
  });

  it('rejects non-array, non-string, empty and whitespace-only aliases in practice overlays', () => {
    const badPayloads: unknown[] = [
      'recare',
      42,
      true,
      {},
      null,
      [''],
      ['   '],
      ['ok', '\t\n'],
      ['ok', 123],
      ['ok', null],
      ['ok', {}],
    ];
    for (const badAliases of badPayloads) {
      const result = mergePracticeOverlay(
        base,
        {
          'goto.today': { label: 'Should Not Apply' },
          'goto.recall': { aliases: badAliases },
        },
        handlers(),
      );
      assert.equal(result.applied, false, `expected rejection for ${JSON.stringify(badAliases)}`);
      assert.equal(result.registry, base);
      assert.equal(result.errors[0]?.code, 'invalid-field');
      assert.equal(result.errors[0]?.field, 'aliases');
    }
  });

  it('rejects any overlay attempt to add or modify alt with disallowed-field and preserves base alt on allowed patches', () => {
    const withAlt: Registry = {
      ...base,
      'goto.today': entry('t', 'Today', {
        run: 'open_chart',
        alt: { label: 'Open a day', run: 'reschedule_appointment', description: 'Pick a day' },
      }),
    };
    const addAlt = mergePracticeOverlay(
      base,
      {
        'goto.today': { alt: { label: 'Injected', run: 'reschedule_appointment' } },
      },
      handlers(),
    );
    assert.equal(addAlt.applied, false);
    assert.equal(addAlt.registry, base);
    assert.equal(addAlt.errors[0]?.code, 'disallowed-field');
    assert.equal(addAlt.errors[0]?.field, 'alt');
    assert.equal(addAlt.registry['goto.today']?.alt, undefined);

    const modifyAlt = mergePracticeOverlay(
      withAlt,
      {
        'goto.today': { label: 'Jump', alt: { label: 'Hijacked', run: 'open_chart' } },
      },
      handlers(),
    );
    assert.equal(modifyAlt.applied, false);
    assert.equal(modifyAlt.registry, withAlt);
    assert.equal(modifyAlt.errors[0]?.code, 'disallowed-field');
    assert.equal(modifyAlt.errors[0]?.field, 'alt');
    assert.equal(modifyAlt.registry['goto.today']?.label, 'Today');
    assert.equal(modifyAlt.registry['goto.today']?.alt?.label, 'Open a day');

    const newLinkWithAlt = mergePracticeOverlay(
      base,
      {
        'goto.shortcut_alt': {
          key: 'w',
          label: 'Shortcut',
          target: 'goto.today',
          alt: { label: 'No', run: 'open_chart' },
        },
      },
      handlers(),
    );
    assert.equal(newLinkWithAlt.applied, false);
    assert.equal(newLinkWithAlt.registry, base);
    assert.equal(newLinkWithAlt.errors.some((error) => error.code === 'disallowed-field' && error.field === 'alt'), true);

    const allowedRelabel = mergePracticeOverlay(
      withAlt,
      { 'goto.today': { label: 'Jump to Today' } },
      handlers(),
    );
    assert.equal(allowedRelabel.applied, true);
    assert.equal(allowedRelabel.registry['goto.today']?.label, 'Jump to Today');
    assert.deepEqual(allowedRelabel.registry['goto.today']?.alt, withAlt['goto.today']?.alt);
  });
});

describe('authored alt variants', () => {
  it('lints alt only on action entries with non-empty label and registered run', () => {
    const onSubmenu: Registry = {
      goto: entry('g', 'Go to', { alt: { label: 'Other', run: 'open_chart' } }),
      'goto.today': entry('t', 'Today', { run: 'open_chart' }),
    };
    assert.deepEqual(
      lint(onSubmenu, handlers(), []).map((error) => [error.code, error.id]),
      [['invalid-alt', 'goto']],
    );

    const onLink: Registry = {
      today: entry('t', 'Today', { run: 'open_chart' }),
      link: entry('l', 'Jump', { target: 'today', alt: { label: 'Other', run: 'open_chart' } }),
    };
    assert.deepEqual(
      lint(onLink, handlers(), []).map((error) => [error.code, error.id]),
      [['invalid-alt', 'link']],
    );

    const onProvider: Registry = {
      find: entry('f', 'Find', { provider: 'patients', alt: { label: 'Other', run: 'open_chart' } }),
    };
    assert.deepEqual(
      lint(onProvider, handlers(), []).map((error) => [error.code, error.id]),
      [['invalid-alt', 'find']],
    );

    const blankFields: Registry = {
      today: entry('t', 'Today', { run: 'open_chart', alt: { label: '   ', run: '' } }),
    };
    assert.deepEqual(
      lint(blankFields, handlers(), []).map((error) => error.code),
      ['invalid-alt', 'invalid-alt'],
    );

    const missingRun: Registry = {
      today: entry('t', 'Today', { run: 'open_chart', alt: { label: 'Alt', run: 'does_not_exist' } }),
    };
    assert.deepEqual(
      lint(missingRun, handlers(), []).map((error) => [error.code, error.id, error.field]),
      [['unregistered', 'today', 'alt.run']],
    );
  });

  it('lints alt.run per screen and flags a reachable row whose alt.run is missing on that screen', () => {
    const reg: Registry = {
      today: entry('t', 'Today', {
        run: 'open_chart',
        alt: { label: 'Reschedule', run: 'reschedule_appointment' },
      }),
    };
    const all = handlers();
    const chartOnly: Handlers = {
      ...all,
      run: { open_chart: all.run.open_chart },
    };
    assert.deepEqual(
      lint(reg, all, [], [{ name: 'schedule', ctx: context([], {}, { screen: 'schedule' }), handlers: all }]),
      [],
    );
    const errors = lint(reg, all, [], [
      { name: 'schedule', ctx: context([], {}, { screen: 'schedule' }), handlers: all },
      { name: 'chart', ctx: context([], {}, { screen: 'chart' }), handlers: chartOnly },
    ]);
    assert.deepEqual(
      errors.map((error) => [error.code, error.id, error.field]),
      [['unregistered', 'today', 'alt.run']],
    );
    assert.match(errors[0]?.message ?? '', /on chart/);
  });

  it('enforces the posting-confirm rule and chart exemption on alt.run independently from primary confirm', () => {
    const postingAltNoConfirm: Registry = {
      today: entry('t', 'Today', {
        run: 'open_chart',
        confirm: true,
        alt: { label: 'Complete', run: 'complete_procedure' },
      }),
    };
    assert.deepEqual(
      lint(postingAltNoConfirm, handlers(), []).map((error) => [error.code, error.id]),
      [['posts-without-confirm', 'today']],
    );

    const postingAltWithConfirm: Registry = {
      today: entry('t', 'Today', {
        run: 'open_chart',
        alt: { label: 'Complete', run: 'complete_procedure', confirm: 'Post completion?' },
      }),
    };
    assert.deepEqual(lint(postingAltWithConfirm, handlers(), []), []);

    const chartHandlersBase = handlers();
    const exemptHandlers: Handlers = {
      ...chartHandlersBase,
      run: {
        ...chartHandlersBase.run,
        record_chart: { fn: noop, posts: true, confirmExemption: CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE },
      },
    };
    const chartAlt: Registry = {
      today: entry('t', 'Today', {
        run: 'open_chart',
        alt: { label: 'Quick chart', run: 'record_chart' },
      }),
    };
    assert.deepEqual(lint(chartAlt, exemptHandlers, []), []);

    const nonPostingChartHandlers: Handlers = {
      ...chartHandlersBase,
      run: { ...chartHandlersBase.run, record_chart: { fn: noop } },
    };
    assert.deepEqual(
      lint(chartAlt, nonPostingChartHandlers, []).map((error) => [error.code, error.id]),
      [['chart-row-not-posting', 'today']],
    );
  });

  it('resolves alt permissions independently from primary in rows, filter and menuScreen', () => {
    const reg: Registry = {
      details: entry('d', 'Details', {
        description: 'View card',
        run: 'open_chart',
        permission: 'patient.view',
        alt: {
          label: 'Update details',
          description: 'Edit demographics',
          run: 'reschedule_appointment',
          permission: 'patient.edit',
          alsoNeeds: ['patient.view'],
        },
      }),
      plain: entry('p', 'Plain', { run: 'open_chart' }),
      secret: entry('s', 'Secret', {
        run: 'open_chart',
        permission: 'chart.view',
        alt: {
          label: 'Open chart view',
          run: 'reschedule_appointment',
          needsAtOffice: ['schedule.book'],
        },
      }),
    };
    const ctx = context(['patient.view'], { 'patient.edit': ['Front desk'], 'schedule.book': ['Front desk'] }, {
      officePermissions: ['schedule.book'],
      breakGlassGrants: ['chart.view'],
      canBreakGlass: true,
      patientId: 'p-1',
    });
    const listed = rows(reg, '', ctx, handlers());
    const details = listed.find((row) => row.id === 'details');
    assert.equal(details?.dimmed, false);
    assert.equal(details?.permission, undefined);
    assert.deepEqual(details?.alt, {
      label: 'Update details',
      run: 'reschedule_appointment',
      description: 'Edit demographics',
      dimmed: true,
      permission: 'patient.edit',
      denied: 'Needs patient.edit. Front desk can do this.',
      canBreakGlass: false,
    });

    const secret = listed.find((row) => row.id === 'secret');
    assert.equal(secret?.dimmed, true);
    assert.equal(secret?.permission, 'chart.view');
    assert.equal(secret?.alt?.dimmed, false);
    assert.equal(secret?.alt?.permission, undefined);

    const bgReg: Registry = {
      peek: entry('k', 'Peek', {
        run: 'open_chart',
        alt: { label: 'Open chart', run: 'reschedule_appointment', permission: 'chart.view' },
      }),
    };
    const [peek] = rows(bgReg, '', ctx, handlers());
    assert.equal(peek?.alt?.dimmed, true);
    assert.equal(peek?.alt?.canBreakGlass, true);

    const hits = filter(reg, '', 'details', ctx, handlers());
    assert.equal(hits[0]?.alt?.label, 'Update details');
    assert.equal(hits[0]?.alt?.dimmed, true);

    const normalScreen = menuScreen(reg, openRoot(), ctx, handlers(), 'Schedule', false);
    const normalDetails = normalScreen.rows.find((row) => row.id === 'details');
    assert.equal(normalScreen.altHeld, undefined);
    assert.equal(normalDetails?.label, 'Details');
    assert.equal(normalDetails?.detail, 'View card');
    assert.equal(normalDetails?.dimmed, false);
    assert.equal(normalDetails?.altActive, undefined);

    const altScreen = menuScreen(reg, openRoot(), ctx, handlers(), 'Schedule', true);
    const altDetails = altScreen.rows.find((row) => row.id === 'details');
    const altPlain = altScreen.rows.find((row) => row.id === 'plain');
    const altSecret = altScreen.rows.find((row) => row.id === 'secret');
    assert.equal(altScreen.altHeld, true);
    assert.equal(altDetails?.label, 'Update details');
    assert.equal(altDetails?.detail, 'Edit demographics');
    assert.equal(altDetails?.dimmed, true);
    assert.equal(altDetails?.permission, 'patient.edit');
    assert.equal(altDetails?.altActive, true);
    assert.equal(altPlain?.label, 'Plain');
    assert.equal(altPlain?.altActive, undefined);
    assert.equal(altSecret?.label, 'Open chart view');
    assert.equal(altSecret?.dimmed, false);
    assert.equal(altSecret?.permission, undefined);
    assert.equal(altSecret?.altActive, true);
  });

  it('activates alt with its own permission denial, break-glass offer, confirm prompt, and leaves non-alt rows unchanged', () => {
    const reg: Registry = {
      details: entry('d', 'Details', {
        run: 'open_chart',
        permission: 'patient.view',
        alt: {
          label: 'Open clinical chart',
          run: 'reschedule_appointment',
          permission: 'chart.view',
        },
      }),
      danger: entry('x', 'Run safe', {
        run: 'open_chart',
        alt: {
          label: 'Complete procedure',
          run: 'complete_procedure',
          confirm: 'Post this completion now?',
        },
      }),
      plain: entry('p', 'Plain', { run: 'open_chart' }),
    };
    const ctx = context(['patient.view'], { 'chart.view': ['Dentist'] }, {
      breakGlassGrants: ['chart.view'],
      canBreakGlass: true,
      patientId: 'p-1',
    });

    const deniedEnter = pressMenu(openRoot(), 'Enter', reg, ctx, handlers(), true);
    assert.equal(deniedEnter?.run, null);
    assert.equal(deniedEnter?.overlay.type, 'menu');
    if (deniedEnter?.overlay.type === 'menu') {
      assert.equal(deniedEnter.overlay.denied, 'chart.view');
      const screen = menuScreen(reg, deniedEnter.overlay, ctx, handlers(), 'Schedule', true);
      assert.equal(screen.denied, 'Needs chart.view. Dentist can do this.');
      assert.equal(screen.rows.some((row) => row.id === BREAK_GLASS_ROW_ID), true);
    }

    const confirmStep = pressMenu(openRoot(), 'x', reg, ctx, handlers(), true);
    assert.equal(confirmStep?.run, null);
    assert.equal(confirmStep?.overlay.type, 'menu');
    if (confirmStep?.overlay.type === 'menu') {
      assert.equal(confirmStep.overlay.confirmId, 'danger');
      assert.equal(confirmStep.overlay.confirmAlt, true);
      const confirmScreen = menuScreen(reg, confirmStep.overlay, ctx, handlers(), 'Schedule', false);
      assert.deepEqual(confirmScreen.confirm, {
        id: 'danger',
        label: 'Complete procedure',
        prompt: 'Post this completion now?',
      });
      const accepted = pressMenu(confirmStep.overlay, 'Enter', reg, ctx, handlers(), false);
      assert.deepEqual(accepted, { overlay: { type: 'closed' }, run: 'complete_procedure', route: 'danger' });

      const cancelled = pressMenu(confirmStep.overlay, 'Escape', reg, ctx, handlers(), false);
      assert.equal(cancelled?.overlay.type === 'menu' ? cancelled.overlay.confirmId : 'bad', null);
      assert.equal(cancelled?.overlay.type === 'menu' ? cancelled.overlay.confirmAlt : 'bad', undefined);
    }

    const plainAlt = activateRow(openRoot(), 'plain', reg, ctx, handlers(), true);
    assert.deepEqual(plainAlt, { overlay: { type: 'closed' }, run: 'open_chart', route: 'plain' });

    const unmatched = pressMenu(openRoot(), 'z', reg, ctx, handlers(), true);
    assert.equal(unmatched?.overlay.type === 'menu' ? unmatched.overlay.stack[0]?.filter : 'bad', '');
  });

  it('normalizes Alt+letter keys across Linux/Windows ASCII and macOS composed/dead keys', () => {
    assert.equal(menuKeyForEvent({ key: 't', code: 'KeyT', altKey: false }), 't');
    assert.equal(menuKeyForEvent({ key: 't', code: 'KeyT', altKey: true }), 't');
    assert.equal(menuKeyForEvent({ key: 'å', code: 'KeyA', altKey: true }), 'a');
    assert.equal(menuKeyForEvent({ key: '†', code: 'KeyT', altKey: true }), 't');
    assert.equal(menuKeyForEvent({ key: 'Dead', code: 'KeyE', altKey: true }), 'e');
    assert.equal(menuKeyForEvent({ key: '£', code: 'Digit3', altKey: true }), '3');
    assert.equal(menuKeyForEvent({ key: '÷', code: 'Slash', altKey: true, shiftKey: true }), '?');
    assert.equal(menuKeyForEvent({ key: 'Enter', code: 'Enter', altKey: true }), 'Enter');
    assert.equal(menuKeyForEvent({ key: 'Escape', code: 'Escape', altKey: true }), 'Escape');
  });

  it('preserves alt preview, token highlighting, and activation across alias, multi-word, and practice-overlay searches', () => {
    const reg: Registry = {
      patient: entry('p', 'Patient'),
      'patient.details': entry('d', 'Details', {
        aliases: ['demographics', 'patient info'],
        description: 'View patient record',
        run: 'open_chart',
        permission: 'patient.view',
        alt: {
          label: 'Update details',
          description: 'Edit patient demographics',
          run: 'reschedule_appointment',
          permission: 'patient.edit',
          alsoNeeds: ['patient.view'],
        },
      }),
    };
    const ctx = context(['patient.view', 'patient.edit']);
    const aliasHits = filter(reg, '', 'demographics', ctx, handlers());
    assert.deepEqual(aliasHits.map((hit) => hit.id), ['patient.details']);
    assert.equal(aliasHits[0]?.alt?.label, 'Update details');

    const aliasOverlay: MenuOverlay = {
      type: 'menu',
      stack: [{ menuId: '', filter: 'demographics', index: 0 }],
      confirmId: null,
      denied: null,
    };
    const aliasAltScreen = menuScreen(reg, aliasOverlay, ctx, handlers(), 'Schedule', true);
    assert.equal(aliasAltScreen.rows[0]?.id, 'patient.details');
    assert.equal(aliasAltScreen.rows[0]?.label, 'Update details');
    assert.equal(aliasAltScreen.rows[0]?.detail, 'Edit patient demographics');
    assert.equal(aliasAltScreen.rows[0]?.altActive, true);
    const aliasActivated = pressMenu(aliasOverlay, 'Enter', reg, ctx, handlers(), true);
    assert.deepEqual(aliasActivated, {
      overlay: { type: 'closed' },
      run: 'reschedule_appointment',
      route: 'patient.details',
    });

    const multiWordOverlay: MenuOverlay = {
      type: 'menu',
      stack: [{ menuId: '', filter: '  patient   details  ', index: 0 }],
      confirmId: null,
      denied: null,
    };
    const multiWordAltScreen = menuScreen(reg, multiWordOverlay, ctx, handlers(), 'Schedule', true);
    assert.equal(multiWordAltScreen.rows[0]?.id, 'patient.details');
    assert.equal(multiWordAltScreen.rows[0]?.label, 'Update details');
    assert.deepEqual(multiWordAltScreen.rows[0]?.pieces, [
      { text: 'Update ', match: false },
      { text: 'details', match: true },
    ]);

    const merged = mergePracticeOverlay(
      reg,
      { 'patient.details': { aliases: ['chart header', 'bio'] } },
      handlers(),
    );
    assert.equal(merged.applied, true);
    assert.deepEqual(merged.registry['patient.details']?.aliases, ['chart header', 'bio']);
    assert.equal(merged.registry['patient.details']?.alt?.label, 'Update details');
    const overlayHits = filter(merged.registry, '', 'bio', ctx, handlers());
    assert.deepEqual(overlayHits.map((hit) => hit.id), ['patient.details']);
    assert.equal(overlayHits[0]?.alt?.label, 'Update details');
  });
});
