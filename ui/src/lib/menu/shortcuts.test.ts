import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { KEY_OWNERS, type CardName } from '../keyOwner.ts';
import { menuAriaShortcut, undoAriaShortcut } from '../undoKey.ts';
import { footerActions } from '../visitTrack.ts';
import { reviewCardKey } from './breakglass.ts';
import { cardKey } from './claims.ts';
import { kindOf } from './model.ts';
import { registry, scheduleHotkeys } from './registry.ts';
import { lintHandlers } from './shell.ts';
import {
  MODIFIER_PLANES,
  SHIPPED_SHORTCUTS,
  detectShortcutConflicts,
  normalizeChord,
  validateShortcutPlanes,
  type ShortcutDeclaration,
} from './shortcuts.ts';

function binding(over: Partial<ShortcutDeclaration> & Pick<ShortcutDeclaration, 'id' | 'chord'>): ShortcutDeclaration {
  return {
    plane: 'screen',
    scope: 'schedule',
    description: over.id,
    ...over,
  };
}

describe('normalizeChord', () => {
  it('canonicalizes modifier order, aliases, symbols, casing, and platform Mod bindings', () => {
    assert.equal(normalizeChord('Shift+Ctrl+K'), 'Ctrl+Shift+K');
    assert.equal(normalizeChord('Ctrl+Shift+k'), 'Ctrl+Shift+K');
    assert.equal(normalizeChord('Alt+Shift+Cmd+Ctrl+b'), 'Ctrl+Cmd+Alt+Shift+B');
    assert.equal(normalizeChord('Control+Option+Shift+enter'), 'Ctrl+Alt+Shift+Enter');
    assert.equal(normalizeChord('Ctrl+ '), 'Ctrl+Space');
    assert.equal(normalizeChord('Ctrl + Spacebar'), 'Ctrl+Space');
    assert.equal(normalizeChord(' '), 'Space');
    assert.equal(normalizeChord('space'), 'Space');
    assert.equal(normalizeChord('Esc'), 'Escape');
    assert.equal(normalizeChord('Shift+Left'), 'Shift+ArrowLeft');
    assert.equal(normalizeChord('↑'), 'ArrowUp');
    assert.equal(normalizeChord('Ctrl++'), 'Ctrl+Plus');
    assert.equal(normalizeChord('f12'), 'F12');
    assert.equal(normalizeChord('/'), '/');
    assert.equal(normalizeChord('?'), '?');
    assert.equal(normalizeChord('Mod+k', 'mac'), 'Cmd+K');
    assert.equal(normalizeChord('Mod+k', 'other'), 'Ctrl+K');
    assert.equal(normalizeChord('Mod+z', 'mac'), 'Cmd+Z');
    assert.equal(normalizeChord('Mod+z', 'other'), 'Ctrl+Z');
    assert.equal(normalizeChord('CmdOrCtrl+Shift+p', 'mac'), 'Cmd+Shift+P');
    assert.equal(normalizeChord('CmdOrCtrl+Shift+p', 'other'), 'Ctrl+Shift+P');
  });

  it('rejects empty, modifier-only, duplicate-modifier, non-space whitespace, malformed, and unknown chord tokens', () => {
    assert.throws(() => normalizeChord(''), /empty chord/);
    assert.throws(() => normalizeChord('\t'), /control or tab whitespace/);
    assert.throws(() => normalizeChord('\n'), /control or tab whitespace/);
    assert.throws(() => normalizeChord('\r'), /control or tab whitespace/);
    assert.throws(() => normalizeChord('Ctrl+\t'), /control or tab whitespace/);
    assert.throws(() => normalizeChord('Ctrl+\n'), /control or tab whitespace/);
    assert.throws(() => normalizeChord('Ctrl'), /missing key/);
    assert.throws(() => normalizeChord('Ctrl+Shift'), /missing key/);
    assert.throws(() => normalizeChord('Ctrl+Ctrl+K'), /duplicate modifier "Ctrl"/);
    assert.throws(() => normalizeChord('Control+Ctrl+K'), /duplicate modifier "Ctrl"/);
    assert.throws(() => normalizeChord('Mod+Ctrl+K', 'other'), /duplicate modifier "Ctrl"/);
    assert.throws(() => normalizeChord('Mod+Cmd+K', 'mac'), /duplicate modifier "Cmd"/);
    assert.throws(() => normalizeChord('Ctrl+'), /trailing "\+"/);
    assert.throws(() => normalizeChord('Ctrl++K'), /empty modifier/);
    assert.throws(() => normalizeChord('Hyper+K'), /unknown modifier/);
    assert.throws(() => normalizeChord('Ctrl+NotAKey'), /unknown key/);
  });
});

describe('detectShortcutConflicts', () => {
  it('reports zero unintentional conflicts and zero plane errors for SHIPPED_SHORTCUTS', () => {
    assert.deepEqual(MODIFIER_PLANES, ['global', 'shell', 'screen', 'alt-variant']);
    assert.deepEqual(detectShortcutConflicts(SHIPPED_SHORTCUTS), []);
    assert.deepEqual(validateShortcutPlanes(SHIPPED_SHORTCUTS), []);

    const shellIds = SHIPPED_SHORTCUTS.filter((item) => item.plane === 'shell').map((item) => item.id);
    assert.deepEqual(shellIds, ['shell.menu', 'shell.menu_alias', 'shell.undo', 'shell.find', 'shell.help', 'shell.key_hints']);
    assert.equal(SHIPPED_SHORTCUTS.filter((item) => item.plane === 'global').length, 0);
    assert.equal(SHIPPED_SHORTCUTS.filter((item) => item.plane === 'alt-variant').length, 0);

    const spaceEntries = SHIPPED_SHORTCUTS.filter((item) => normalizeChord(item.chord) === 'Space');
    assert.deepEqual(
      spaceEntries.map((item) => ({ id: item.id, scope: item.scope, overrides: item.exception?.overrides ?? [] })),
      [
        { id: 'schedule.space', scope: 'schedule', overrides: [] },
        { id: 'chart.quick_line_focus', scope: 'chart', overrides: [] },
        { id: 'perio.quick_line_focus', scope: 'perio', overrides: [] },
        { id: 'perio_probe.skip', scope: 'perio:probe', overrides: ['perio.quick_line_focus'] },
      ],
    );
  });

  it('catches modifier-order and alias collisions without modifying inputs', () => {
    const fixtures: ShortcutDeclaration[] = [
      binding({ id: 'a', chord: 'Shift+Ctrl+K', scope: 'chart' }),
      binding({ id: 'b', chord: 'Ctrl+Shift+k', scope: 'chart' }),
      binding({ id: 'c', chord: 'Ctrl+ ', plane: 'shell', scope: 'all' }),
      binding({ id: 'd', chord: 'Control+Spacebar', plane: 'shell', scope: 'all' }),
      binding({ id: 'e', chord: 'Esc', scope: 'schedule' }),
      binding({ id: 'f', chord: 'Escape', scope: 'schedule' }),
    ];
    const snapshot = structuredClone(fixtures);
    const conflicts = detectShortcutConflicts(fixtures);

    assert.deepEqual(
      conflicts.map((conflict) => ({
        chord: conflict.chord,
        platforms: conflict.platforms,
        pair: [conflict.first.id, conflict.second.id],
      })),
      [
        { chord: 'Ctrl+Shift+K', platforms: ['mac', 'other'], pair: ['a', 'b'] },
        { chord: 'Ctrl+Space', platforms: ['mac', 'other'], pair: ['c', 'd'] },
        { chord: 'Escape', platforms: ['mac', 'other'], pair: ['e', 'f'] },
      ],
    );
    assert.deepEqual(fixtures, snapshot);
  });

  it('catches platform-specific Mod collisions on mac or other', () => {
    const macFixture: ShortcutDeclaration[] = [
      binding({ id: 'shell.k', chord: 'Mod+K', plane: 'shell', scope: 'all' }),
      binding({ id: 'chart.cmd_k', chord: 'Cmd+K', scope: 'chart' }),
    ];
    const macConflicts = detectShortcutConflicts(macFixture);
    assert.equal(macConflicts.length, 1);
    assert.equal(macConflicts[0].chord, 'Cmd+K');
    assert.deepEqual(macConflicts[0].platforms, ['mac']);

    const otherFixture: ShortcutDeclaration[] = [
      binding({ id: 'shell.k', chord: 'Mod+K', plane: 'shell', scope: 'all' }),
      binding({ id: 'chart.ctrl_k', chord: 'Ctrl+K', scope: 'chart' }),
    ];
    const otherConflicts = detectShortcutConflicts(otherFixture);
    assert.equal(otherConflicts.length, 1);
    assert.equal(otherConflicts[0].chord, 'Ctrl+K');
    assert.deepEqual(otherConflicts[0].platforms, ['other']);
  });

  it('catches global vs shell, global vs screen, shell vs screen, and same-screen duplicates', () => {
    const globalVsShell = detectShortcutConflicts([
      binding({ id: 'global.menu', chord: 'Ctrl+Space', plane: 'global', scope: 'all' }),
      binding({
        id: 'shell.menu',
        chord: 'Ctrl+ ',
        plane: 'shell',
        scope: 'all',
        exception: { overrides: ['global.menu'], reason: 'Global cannot be excused' },
      }),
    ]);
    assert.equal(globalVsShell.length, 1);
    assert.match(globalVsShell[0].reason, /global plane/);

    const globalVsScreen = detectShortcutConflicts([
      binding({ id: 'global.quick', chord: 'Shift+ArrowLeft', plane: 'global', scope: 'all' }),
      binding({
        id: 'chart.extend',
        chord: 'Shift+Left',
        plane: 'screen',
        scope: 'chart',
        exception: { overrides: ['global.quick'], reason: 'Global cannot be excused even across scopes' },
      }),
    ]);
    assert.equal(globalVsScreen.length, 1);
    assert.equal(globalVsScreen[0].chord, 'Shift+ArrowLeft');

    const shellVsScreen = detectShortcutConflicts([
      binding({ id: 'shell.find', chord: '/', plane: 'shell', scope: 'all' }),
      binding({ id: 'schedule.search', chord: '/', plane: 'screen', scope: 'schedule' }),
      binding({ id: 'card.search', chord: '/', plane: 'screen', scope: 'card:ledger' }),
    ]);
    assert.deepEqual(
      shellVsScreen.map((item) => [item.first.id, item.second.id]),
      [
        ['shell.find', 'schedule.search'],
        ['shell.find', 'card.search'],
      ],
    );

    const sameScreen = detectShortcutConflicts([
      binding({ id: 'schedule.first_j', chord: 'j', scope: 'schedule' }),
      binding({
        id: 'schedule.second_j',
        chord: 'J',
        scope: 'schedule',
        exception: { overrides: ['schedule.first_j'], reason: 'Same scope is never excusable' },
      }),
    ]);
    assert.equal(sameScreen.length, 1);
    assert.match(sameScreen[0].reason, /duplicate chord J in scope schedule/);
  });

  it('flags unannotated cross-mode collisions and accepts only explicitly annotated cross-mode exceptions', () => {
    const unannotated = detectShortcutConflicts([
      binding({ id: 'perio.quick_line', chord: 'Space', scope: 'perio' }),
      binding({ id: 'perio_probe.skip', chord: ' ', scope: 'perio:probe' }),
    ]);
    assert.equal(unannotated.length, 1);
    assert.match(unannotated[0].reason, /unannotated cross-mode collision/);

    const blankReason = detectShortcutConflicts([
      binding({ id: 'perio.quick_line', chord: 'Space', scope: 'perio' }),
      binding({
        id: 'perio_probe.skip',
        chord: 'Space',
        scope: 'perio:probe',
        exception: { overrides: ['perio.quick_line'], reason: '   ' },
      }),
    ]);
    assert.equal(blankReason.length, 1);

    const annotated = detectShortcutConflicts([
      binding({ id: 'perio.quick_line', chord: 'Space', scope: 'perio' }),
      binding({
        id: 'perio_probe.skip',
        chord: 'Space',
        scope: 'perio:probe',
        exception: {
          overrides: ['perio.quick_line'],
          reason: 'Focused perio cell uses Space as probe skip instead of quick-line focus.',
        },
      }),
    ]);
    assert.deepEqual(annotated, []);

    const thirdUnannotated = detectShortcutConflicts([
      binding({ id: 'perio.quick_line', chord: 'Space', scope: 'perio' }),
      binding({
        id: 'perio_probe.skip',
        chord: 'Space',
        scope: 'perio:probe',
        exception: {
          overrides: ['perio.quick_line'],
          reason: 'Focused perio cell uses Space as probe skip.',
        },
      }),
      binding({ id: 'perio_probe.rogue', chord: 'Space', scope: 'perio:probe' }),
    ]);
    assert.deepEqual(
      thirdUnannotated.map((item) => [item.first.id, item.second.id]),
      [
        ['perio.quick_line', 'perio_probe.rogue'],
        ['perio_probe.skip', 'perio_probe.rogue'],
      ],
    );

    const nonOverlappingScreens = detectShortcutConflicts([
      binding({ id: 'schedule.prev', chord: '[', scope: 'schedule' }),
      binding({ id: 'chart.prev', chord: '[', scope: 'chart' }),
      binding({ id: 'ledger.charge', chord: 'c', scope: 'card:ledger' }),
      binding({ id: 'claims.close', chord: 'c', scope: 'card:claims' }),
    ]);
    assert.deepEqual(nonOverlappingScreens, []);
  });
});

describe('validateShortcutPlanes', () => {
  it('enforces plane scopes, Alt-variant rules, and exception target validity', () => {
    const validAltVariant: ShortcutDeclaration[] = [
      binding({ id: 'chart.tooth_card', chord: 'h', scope: 'chart' }),
      binding({
        id: 'chart.tooth_card_alt',
        chord: 'Alt+h',
        plane: 'alt-variant',
        scope: 'chart',
        baseId: 'chart.tooth_card',
      }),
    ];
    assert.deepEqual(validateShortcutPlanes(validAltVariant), []);
    assert.deepEqual(detectShortcutConflicts(validAltVariant), []);

    const badPlanes: ShortcutDeclaration[] = [
      binding({ id: 'dup', chord: 'a', scope: 'schedule' }),
      binding({ id: 'dup', chord: 'b', scope: 'schedule' }),
      binding({ id: 'ok.global', chord: 'Ctrl+Shift+O', plane: 'global', scope: 'all' }),
      binding({ id: 'bad.global', chord: 'Ctrl+Shift+G', plane: 'global', scope: 'schedule' }),
      binding({ id: 'bad.screen', chord: 'x', plane: 'screen', scope: 'all' }),
      binding({ id: 'bad.screen_alt', chord: 'Alt+x', plane: 'screen', scope: 'chart' }),
      binding({ id: 'bad.alt_no_mod', chord: 'h', plane: 'alt-variant', scope: 'schedule', baseId: 'dup' }),
      binding({ id: 'bad.alt_no_base', chord: 'Alt+z', plane: 'alt-variant', scope: 'chart' }),
      binding({ id: 'bad.alt_mismatch', chord: 'Alt+y', plane: 'alt-variant', scope: 'schedule', baseId: 'dup' }),
      binding({ id: 'bad.alt_wrong_scope', chord: 'Alt+a', plane: 'alt-variant', scope: 'chart', baseId: 'dup' }),
      binding({ id: 'bad.invalid_base', chord: 'Ctrl+', plane: 'screen', scope: 'chart' }),
      binding({
        id: 'alt.of_invalid_base',
        chord: 'Alt+h',
        plane: 'alt-variant',
        scope: 'chart',
        baseId: 'bad.invalid_base',
      }),
      binding({
        id: 'bad.exception',
        chord: 'q',
        plane: 'screen',
        scope: 'perio:probe',
        exception: { overrides: ['missing.id'], reason: 'Stale target' },
      }),
      binding({
        id: 'bad.global_with_exception',
        chord: 'Ctrl+Shift+E',
        plane: 'global',
        scope: 'all',
        exception: { overrides: ['dup'], reason: 'Global cannot declare exceptions' },
      }),
      binding({
        id: 'bad.exception_targets_global',
        chord: 'Ctrl+Shift+O',
        plane: 'screen',
        scope: 'chart',
        exception: { overrides: ['ok.global'], reason: 'Cannot override global' },
      }),
    ];
    const codes = validateShortcutPlanes(badPlanes).map((error) => `${error.id}:${error.code}`);
    assert.deepEqual(codes, [
      'dup:duplicate-id',
      'bad.invalid_base:invalid-chord',
      'bad.global:invalid-scope',
      'bad.screen:invalid-scope',
      'bad.screen_alt:alt-on-non-alt-plane',
      'bad.alt_no_mod:alt-variant-missing-alt',
      'bad.alt_no_mod:alt-variant-base-mismatch',
      'bad.alt_no_base:alt-variant-missing-base',
      'bad.alt_mismatch:alt-variant-base-mismatch',
      'bad.alt_wrong_scope:invalid-scope',
      'bad.exception:invalid-exception',
      'bad.global_with_exception:invalid-exception',
      'bad.exception_targets_global:invalid-exception',
    ]);
  });
});

describe('SHIPPED_SHORTCUTS consistency with live registry, shell, cards, and App.svelte', () => {
  it('resolves every route in SHIPPED_SHORTCUTS to a real entry and handler in registry/shell', () => {
    const handlers = lintHandlers();
    const routed = SHIPPED_SHORTCUTS.filter((item) => item.route !== undefined);
    assert.ok(routed.length > 35);
    for (const item of routed) {
      const route = item.route ?? '';
      const entry = registry[route];
      assert.notEqual(entry, undefined, `route ${route} on ${item.id} missing from registry`);
      const kind = kindOf(entry);
      if (kind === 'action') {
        assert.ok(entry.run !== undefined && entry.run in handlers.run, `run handler ${entry.run} missing for ${route}`);
        if (entry.alt !== undefined) {
          assert.ok(entry.alt.run in handlers.run, `alt run handler ${entry.alt.run} missing for ${route}`);
        }
      } else if (entry.provider !== undefined) {
        assert.ok(
          entry.provider in handlers.provider,
          `provider ${entry.provider} missing for ${route}`,
        );
      } else if (kind === 'link') {
        assert.ok(entry.target !== undefined && entry.target in registry, `link target ${entry.target} missing for ${route}`);
      }
    }
  });

  it('matches scheduleHotkeys, undoKey, footerActions, claims cardKey, and reviews reviewCardKey', () => {
    for (const [key, route] of Object.entries(scheduleHotkeys)) {
      const normalized = normalizeChord(key);
      const expectedPlane = key === '/' || key === '?' ? 'shell' : 'screen';
      const expectedScope = expectedPlane === 'shell' ? 'all' : 'schedule';
      const found = SHIPPED_SHORTCUTS.find(
        (item) =>
          item.plane === expectedPlane &&
          item.scope === expectedScope &&
          normalizeChord(item.chord) === normalized &&
          item.route === route,
      );
      assert.notEqual(found, undefined, `scheduleHotkeys[${key}] -> ${route} missing from SHIPPED_SHORTCUTS`);
    }

    const shellMenu = SHIPPED_SHORTCUTS.find((item) => item.id === 'shell.menu');
    const shellUndo = SHIPPED_SHORTCUTS.find((item) => item.id === 'shell.undo');
    assert.equal(normalizeChord(shellMenu?.chord ?? '', 'mac'), normalizeChord(menuAriaShortcut(), 'mac'));
    assert.equal(normalizeChord(shellUndo?.chord ?? '', 'mac'), normalizeChord(undoAriaShortcut(true), 'mac'));
    assert.equal(normalizeChord(shellUndo?.chord ?? '', 'other'), normalizeChord(undoAriaShortcut(false), 'other'));

    const claimKeys = ['n', 't', 's', 'e', 'b', 'x', 'c', 'r', 'd', 'a', 'f'];
    const allClaimActions = ['attach', 'submit', 'post_eob', 'unpost_payment', 'close', 'reject', 'deny', 'discard', 'replace'];
    const expectedClaimRoutes: Record<string, string> = {};
    for (const key of claimKeys) {
      const result = cardKey(key, allClaimActions, true, true);
      assert.ok(result !== null && 'route' in result);
      expectedClaimRoutes[normalizeChord(key)] = result.route;
    }
    const declaredClaimRoutes = Object.fromEntries(
      SHIPPED_SHORTCUTS.filter((item) => item.scope === 'card:claims' && item.route !== undefined).map((item) => [
        normalizeChord(item.chord),
        item.route ?? '',
      ]),
    );
    assert.deepEqual(declaredClaimRoutes, expectedClaimRoutes);

    const expectedReviewRoutes: Record<string, string> = {};
    for (const key of ['r', 'f', 'u']) {
      const result = reviewCardKey(
        key,
        {
          id: 'r1',
          patient_id: 'p1',
          patient_name: 'Pat',
          user_id: 'u1',
          user_name: 'Doc',
          reason_code: 'emergency',
          note: null,
          started_at: '2026-11-26T10:00:00Z',
          expires_at: '2026-11-26T12:00:00Z',
          overdue: false,
          allowed_actions: ['review', 'flag'],
        },
        true,
      );
      assert.ok(result !== null && 'route' in result);
      expectedReviewRoutes[normalizeChord(key)] = result.route;
    }
    const declaredReviewRoutes = Object.fromEntries(
      SHIPPED_SHORTCUTS.filter((item) => item.scope === 'card:reviews' && item.route !== undefined).map((item) => [
        normalizeChord(item.chord),
        item.route ?? '',
      ]),
    );
    assert.deepEqual(declaredReviewRoutes, expectedReviewRoutes);
  });

  it('tracks every CardName in keyOwner.ts, App.svelte shell/ledger keys, and Chart.svelte Space carve-out', () => {
    const ownerCards = new Set<CardName>(
      KEY_OWNERS.map((row) => row.owner).filter(
        (owner): owner is CardName =>
          owner !== 'working' && owner !== 'menu' && owner !== 'keys' && owner !== 'screen',
      ),
    );
    const shortcutCards = new Set(
      SHIPPED_SHORTCUTS.filter((item) => item.scope.startsWith('card:')).map(
        (item) => item.scope.slice('card:'.length) as CardName,
      ),
    );
    assert.deepEqual([...shortcutCards].sort(), [...ownerCards].sort());

    const appSource = readFileSync(new URL('../../App.svelte', import.meta.url), 'utf8');
    const ledgerMatch = appSource.match(/const LEDGER_POST_KEYS = new Set\(\[([^\]]+)\]\);/);
    assert.notEqual(ledgerMatch, null, 'LEDGER_POST_KEYS declaration missing in App.svelte');
    const ledgerKeys = [...(ledgerMatch?.[1].matchAll(/'([a-z])'/g) ?? [])].map((match) => normalizeChord(match[1]));
    const declaredLedgerRoutes = SHIPPED_SHORTCUTS.filter(
      (item) => item.scope === 'card:ledger' && item.route !== undefined,
    ).map((item) => normalizeChord(item.chord));
    assert.deepEqual([...declaredLedgerRoutes].sort(), [...ledgerKeys].sort());

    assert.match(appSource, /shell\.summon\(key === '\/' \? 'find' : 'help'\)/);

    const chartSource = readFileSync(new URL('../chart/Chart.svelte', import.meta.url), 'utf8');
    assert.match(chartSource, /closest\('\[data-perio-cell\]'\) !== null\) return 'pass'/);
  });
});
