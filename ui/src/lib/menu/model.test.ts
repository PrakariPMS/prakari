import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  breakGlassOffered,
  deniedMessage,
  kindOf,
  lint,
  menuScreen,
  openRoot,
  permissionsForPatient,
  pressMenu,
  pushInput,
  pushSelect,
  rows,
  summon,
} from './model.ts';
import type { Entry, Handlers, MenuContext, MenuOverlay, Registry } from './model.ts';

const noop = () => {};

function entry(key: string, label: string, over: Partial<Entry> = {}): Entry {
  return { key, glyph: key, label, ...over };
}

function makeHandlers(): Handlers {
  return {
    run: {
      open_chart: { fn: noop },
      post_payment: { fn: noop, posts: true },
      view_ledger: { fn: noop },
    },
    when: {
      always: () => true,
      never: () => false,
    },
    checked: {},
    provider: {},
  };
}

function ctx(permissions: readonly string[] = [], over: Partial<MenuContext> = {}): MenuContext {
  return { permissions, officePermissions: permissions, screen: 'schedule', ...over };
}

describe('menu model permission and navigation invariants', () => {
  it('classifies actions, links, and submenus by entry shape', () => {
    assert.equal(kindOf(entry('p', 'Pay', { run: 'post_payment' })), 'action');
    assert.equal(kindOf(entry('g', 'Chart', { target: 'chart' })), 'link');
    assert.equal(kindOf(entry('a', 'Appointment')), 'submenu');
    assert.equal(kindOf(entry('x', 'Both', { run: 'open_chart', target: 'chart' })), 'action');
  });

  it('enforces permission, alsoNeeds, and needsAtOffice when rendering and summoning rows', () => {
    const reg: Registry = {
      pay: entry('p', 'Take payment', {
        run: 'post_payment',
        permission: 'ledger.view',
        alsoNeeds: ['payment.take'],
        needsAtOffice: ['payment.take'],
      }),
      hidden: entry('h', 'Hidden', { when: 'never', run: 'open_chart' }),
    };
    const handlers = makeHandlers();
    const missingRead = rows(reg, '', ctx(['payment.take']), handlers);
    assert.equal(missingRead.length, 1);
    assert.equal(missingRead[0].dimmed, true);
    assert.deepEqual(summon(reg, 'pay', ctx(['payment.take']), handlers), {
      type: 'denied',
      permission: 'ledger.view',
    });

    const missingOffice = ctx(['ledger.view', 'payment.take'], { officePermissions: ['ledger.view'] });
    assert.deepEqual(summon(reg, 'pay', missingOffice, handlers), {
      type: 'denied',
      permission: 'payment.take',
    });

    const allowed = ctx(['ledger.view', 'payment.take'], { officePermissions: ['ledger.view', 'payment.take'] });
    assert.equal(rows(reg, '', allowed, handlers)[0].dimmed, false);
    assert.deepEqual(summon(reg, 'pay', allowed, handlers), { type: 'run', name: 'post_payment' });
  });

  it('skips dimmed rows during arrow navigation and refuses Enter when every row is dimmed', () => {
    const reg: Registry = {
      first: entry('a', 'Chart', { run: 'open_chart', permission: 'chart.view' }),
      second: entry('b', 'Ledger', { run: 'view_ledger', permission: 'ledger.view' }),
      third: entry('c', 'Pay', { run: 'post_payment', permission: 'payment.take' }),
    };
    const handlers = makeHandlers();

    const ledgerOnly = ctx(['ledger.view']);
    const opened = openRoot();
    const firstScreen = menuScreen(reg, opened, ledgerOnly, handlers);
    assert.equal(firstScreen.rows.find((row) => row.highlighted)?.id, 'second');

    const moved = pressMenu(opened, 'ArrowDown', reg, ledgerOnly, handlers);
    assert.ok(moved !== null && moved.overlay.type === 'menu');
    assert.equal(
      menuScreen(reg, moved.overlay as MenuOverlay, ledgerOnly, handlers).rows.find((row) => row.highlighted)?.id,
      'second',
    );

    const none = ctx([]);
    assert.equal(menuScreen(reg, openRoot(), none, handlers).rows.find((row) => row.highlighted), undefined);
    const enterNone = pressMenu(openRoot(), 'Enter', reg, none, handlers);
    assert.equal(enterNone?.run, null);
  });

  it('reports duplicate keys, missing handlers, and broken targets via lint', () => {
    const broken: Registry = {
      one: entry('a', 'One', { run: 'missing_run' }),
      two: entry('a', 'Two', { target: 'nonexistent' }),
    };
    const codes = lint(broken, makeHandlers(), []).map((error) => error.code);
    assert.ok(codes.includes('duplicate-key'));
    assert.ok(codes.includes('unregistered'));
    assert.ok(codes.includes('missing-target'));
  });

  it('scopes break-glass offering, denied messages, and patient permissions cleanly', () => {
    assert.equal(breakGlassOffered('chart.view', ['chart.view'], true, 'p1'), true);
    assert.equal(breakGlassOffered('payment.take', ['chart.view'], true, 'p1'), false);
    assert.equal(breakGlassOffered('chart.view', ['chart.view'], false, 'p1'), false);
    assert.equal(breakGlassOffered('chart.view', ['chart.view'], true, null), false);
    assert.match(deniedMessage('ledger.view', ['Billing']), /ledger view/);
    assert.deepEqual(permissionsForPatient(['patient.view'], ['chart.view'], ['p1'], 'p1'), ['patient.view', 'chart.view']);
    assert.deepEqual(permissionsForPatient(['patient.view'], ['chart.view'], ['p1'], 'p2'), ['patient.view']);
    assert.deepEqual(permissionsForPatient(['patient.view'], ['chart.view'], ['p1'], null), ['patient.view']);
  });

  it('manages nested select and input overlays on the overlay stack', () => {
    const selected = pushSelect(openRoot(), [{ id: 'cash', key: '1', label: 'Cash', glyph: 'cash' }], false, 'Method');
    assert.equal(selected.type, 'menu');
    assert.equal(selected.stack.at(-1)?.step, 'select');
    const typed = pushInput(selected, 'Amount');
    assert.equal(typed.stack.length, selected.stack.length + 1);
    assert.equal(typed.stack.at(-1)?.step, 'input');
  });

  it('prefers exact case shortcut matches before falling back to case-insensitive matching', () => {
    const options = [
      { id: 'credit_balances', key: 'c', label: 'Credit balances', glyph: 'rows' as const },
      { id: 'accounting_summary', key: 'C', label: 'Accounting summary', glyph: 'rows' as const },
    ];
    const overlay = pushSelect(openRoot(), options, false, 'Reports');
    const lower = pressMenu(overlay, 'c', {}, makeHandlers());
    assert.equal(lower?.settle?.type, 'resolve');
    if (lower?.settle?.type === 'resolve') assert.equal(lower.settle.value, 'credit_balances');
    const upper = pressMenu(overlay, 'C', {}, makeHandlers());
    assert.equal(upper?.settle?.type, 'resolve');
    if (upper?.settle?.type === 'resolve') assert.equal(upper.settle.value, 'accounting_summary');
  });
});
