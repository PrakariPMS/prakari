import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { KEY_OWNERS, keyOwner, type CardName, type KeyOwner, type KeySnapshot } from './keyOwner.ts';

type Overlay = KeySnapshot['overlay'];

const OVERLAYS: Overlay[] = ['closed', 'working', 'menu', 'keys'];
const CARDS: (CardName | null)[] = [null, 'patient', 'ledger', 'daySheet', 'claims', 'reviews', 'reports', 'estimate', 'goodFaith', 'waitlist', 'export', 'recordBundle', 'intakeRequests', 'apiClients', 'integrations', 'perioHistory', 'patientMerge', 'tasks', 'dailyExceptions', 'workflows', 'huddle', 'scorecard'];

const OWNERS: Record<Overlay, Record<string, KeyOwner>> = {
  closed: { none: 'screen', patient: 'patient', ledger: 'ledger', daySheet: 'daySheet', claims: 'claims', reviews: 'reviews', reports: 'reports', estimate: 'estimate', goodFaith: 'goodFaith', waitlist: 'waitlist', export: 'export', recordBundle: 'recordBundle', intakeRequests: 'intakeRequests', apiClients: 'apiClients', integrations: 'integrations', perioHistory: 'perioHistory', patientMerge: 'patientMerge', tasks: 'tasks', dailyExceptions: 'dailyExceptions', workflows: 'workflows', huddle: 'huddle', scorecard: 'scorecard' },
  working: { none: 'working', patient: 'working', ledger: 'working', daySheet: 'working', claims: 'working', reviews: 'working', reports: 'working', estimate: 'working', goodFaith: 'working', waitlist: 'working', export: 'working', recordBundle: 'working', intakeRequests: 'working', apiClients: 'working', integrations: 'working', perioHistory: 'working', patientMerge: 'working', tasks: 'working', dailyExceptions: 'working', workflows: 'working', huddle: 'working', scorecard: 'working' },
  menu: { none: 'menu', patient: 'patient', ledger: 'menu', daySheet: 'menu', claims: 'menu', reviews: 'menu', reports: 'menu', estimate: 'menu', goodFaith: 'menu', waitlist: 'menu', export: 'menu', recordBundle: 'menu', intakeRequests: 'menu', apiClients: 'menu', integrations: 'menu', perioHistory: 'menu', patientMerge: 'menu', tasks: 'menu', dailyExceptions: 'menu', workflows: 'menu', huddle: 'menu', scorecard: 'menu' },
  keys: { none: 'keys', patient: 'patient', ledger: 'keys', daySheet: 'keys', claims: 'keys', reviews: 'keys', reports: 'keys', estimate: 'keys', goodFaith: 'keys', waitlist: 'keys', export: 'keys', recordBundle: 'keys', intakeRequests: 'keys', apiClients: 'keys', integrations: 'keys', perioHistory: 'keys', patientMerge: 'keys', tasks: 'keys', dailyExceptions: 'keys', workflows: 'keys', huddle: 'keys', scorecard: 'keys' },
};

const CHAIN_LINES: Record<KeyOwner, string> = {
  working: 'App.svelte:1358 overlay.type === working',
  patient: 'App.svelte:1366 patientCard !== null with any overlay',
  ledger: 'App.svelte:1370 ledgerView !== null && overlay closed',
  daySheet: 'App.svelte:1374 daySheetView !== null && overlay closed',
  claims: 'App.svelte:1378 claimsView !== null && overlay closed',
  reviews: 'App.svelte:1382 reviewsView !== null && overlay closed',
  reports: 'no branch today: the reports card follows the other cards',
  estimate: 'estimate card follows the other cards',
  goodFaith: 'good faith estimate card follows the other cards',
  waitlist: 'waitlist card follows the other cards',
  export: 'practice export card follows the other cards',
  recordBundle: 'record bundle card follows the other cards',
  intakeRequests: 'intake requests card follows the other cards',
  apiClients: 'api clients card follows the other cards',
  integrations: 'integrations card follows the other cards',
  perioHistory: 'perio history card follows the other cards',
  patientMerge: 'patient merge preview card follows the other cards',
  tasks: 'staff tasks card follows the other cards',
  dailyExceptions: 'daily exceptions card follows the other cards',
  workflows: 'workflows card follows the other cards',
  huddle: 'morning huddle card follows the other cards',
  scorecard: 'practice scorecard card follows the other cards',
  menu: 'App.svelte:1400 overlay.type === menu',
  keys: 'App.svelte:1404 overlay.type === keys',
  screen: 'App.svelte:1386-1416 the rest of onKeyDown',
};

describe('key owner', () => {
  for (const overlay of OVERLAYS) {
    for (const card of CARDS) {
      const expected = OWNERS[overlay][card ?? 'none'];
      it(`overlay ${overlay} with card ${card ?? 'none'} is owned by ${expected} (${CHAIN_LINES[expected]})`, () => {
        assert.equal(keyOwner({ overlay, card }), expected);
      });
    }
  }

  it('every overlay and card snapshot is owned by the literal owner written out for it', () => {
    const table: { overlay: Overlay; card: CardName | null; owner: KeyOwner }[] = [
      { overlay: 'closed', card: null, owner: 'screen' },
      { overlay: 'closed', card: 'patient', owner: 'patient' },
      { overlay: 'closed', card: 'ledger', owner: 'ledger' },
      { overlay: 'closed', card: 'daySheet', owner: 'daySheet' },
      { overlay: 'closed', card: 'claims', owner: 'claims' },
      { overlay: 'closed', card: 'reviews', owner: 'reviews' },
      { overlay: 'closed', card: 'reports', owner: 'reports' },
      { overlay: 'closed', card: 'estimate', owner: 'estimate' },
      { overlay: 'closed', card: 'goodFaith', owner: 'goodFaith' },
      { overlay: 'closed', card: 'waitlist', owner: 'waitlist' },
      { overlay: 'closed', card: 'export', owner: 'export' },
      { overlay: 'closed', card: 'recordBundle', owner: 'recordBundle' },
      { overlay: 'closed', card: 'intakeRequests', owner: 'intakeRequests' },
      { overlay: 'closed', card: 'apiClients', owner: 'apiClients' },
      { overlay: 'closed', card: 'integrations', owner: 'integrations' },
      { overlay: 'closed', card: 'perioHistory', owner: 'perioHistory' },
      { overlay: 'closed', card: 'patientMerge', owner: 'patientMerge' },
      { overlay: 'closed', card: 'tasks', owner: 'tasks' },
      { overlay: 'closed', card: 'dailyExceptions', owner: 'dailyExceptions' },
      { overlay: 'closed', card: 'workflows', owner: 'workflows' },
      { overlay: 'closed', card: 'huddle', owner: 'huddle' },
      { overlay: 'closed', card: 'scorecard', owner: 'scorecard' },
      { overlay: 'working', card: null, owner: 'working' },
      { overlay: 'working', card: 'patient', owner: 'working' },
      { overlay: 'working', card: 'ledger', owner: 'working' },
      { overlay: 'working', card: 'daySheet', owner: 'working' },
      { overlay: 'working', card: 'claims', owner: 'working' },
      { overlay: 'working', card: 'reviews', owner: 'working' },
      { overlay: 'working', card: 'reports', owner: 'working' },
      { overlay: 'working', card: 'estimate', owner: 'working' },
      { overlay: 'working', card: 'goodFaith', owner: 'working' },
      { overlay: 'working', card: 'waitlist', owner: 'working' },
      { overlay: 'working', card: 'export', owner: 'working' },
      { overlay: 'working', card: 'recordBundle', owner: 'working' },
      { overlay: 'working', card: 'intakeRequests', owner: 'working' },
      { overlay: 'working', card: 'apiClients', owner: 'working' },
      { overlay: 'working', card: 'integrations', owner: 'working' },
      { overlay: 'working', card: 'perioHistory', owner: 'working' },
      { overlay: 'working', card: 'patientMerge', owner: 'working' },
      { overlay: 'working', card: 'tasks', owner: 'working' },
      { overlay: 'working', card: 'dailyExceptions', owner: 'working' },
      { overlay: 'working', card: 'workflows', owner: 'working' },
      { overlay: 'working', card: 'huddle', owner: 'working' },
      { overlay: 'working', card: 'scorecard', owner: 'working' },
      { overlay: 'menu', card: null, owner: 'menu' },
      { overlay: 'menu', card: 'patient', owner: 'patient' },
      { overlay: 'menu', card: 'ledger', owner: 'menu' },
      { overlay: 'menu', card: 'daySheet', owner: 'menu' },
      { overlay: 'menu', card: 'claims', owner: 'menu' },
      { overlay: 'menu', card: 'reviews', owner: 'menu' },
      { overlay: 'menu', card: 'reports', owner: 'menu' },
      { overlay: 'menu', card: 'estimate', owner: 'menu' },
      { overlay: 'menu', card: 'goodFaith', owner: 'menu' },
      { overlay: 'menu', card: 'waitlist', owner: 'menu' },
      { overlay: 'menu', card: 'export', owner: 'menu' },
      { overlay: 'menu', card: 'recordBundle', owner: 'menu' },
      { overlay: 'menu', card: 'intakeRequests', owner: 'menu' },
      { overlay: 'menu', card: 'apiClients', owner: 'menu' },
      { overlay: 'menu', card: 'integrations', owner: 'menu' },
      { overlay: 'menu', card: 'perioHistory', owner: 'menu' },
      { overlay: 'menu', card: 'patientMerge', owner: 'menu' },
      { overlay: 'menu', card: 'tasks', owner: 'menu' },
      { overlay: 'menu', card: 'dailyExceptions', owner: 'menu' },
      { overlay: 'menu', card: 'workflows', owner: 'menu' },
      { overlay: 'menu', card: 'huddle', owner: 'menu' },
      { overlay: 'menu', card: 'scorecard', owner: 'menu' },
      { overlay: 'keys', card: null, owner: 'keys' },
      { overlay: 'keys', card: 'patient', owner: 'patient' },
      { overlay: 'keys', card: 'ledger', owner: 'keys' },
      { overlay: 'keys', card: 'daySheet', owner: 'keys' },
      { overlay: 'keys', card: 'claims', owner: 'keys' },
      { overlay: 'keys', card: 'reviews', owner: 'keys' },
      { overlay: 'keys', card: 'reports', owner: 'keys' },
      { overlay: 'keys', card: 'estimate', owner: 'keys' },
      { overlay: 'keys', card: 'goodFaith', owner: 'keys' },
      { overlay: 'keys', card: 'waitlist', owner: 'keys' },
      { overlay: 'keys', card: 'export', owner: 'keys' },
      { overlay: 'keys', card: 'recordBundle', owner: 'keys' },
      { overlay: 'keys', card: 'intakeRequests', owner: 'keys' },
      { overlay: 'keys', card: 'apiClients', owner: 'keys' },
      { overlay: 'keys', card: 'integrations', owner: 'keys' },
      { overlay: 'keys', card: 'perioHistory', owner: 'keys' },
      { overlay: 'keys', card: 'patientMerge', owner: 'keys' },
      { overlay: 'keys', card: 'tasks', owner: 'keys' },
      { overlay: 'keys', card: 'dailyExceptions', owner: 'keys' },
      { overlay: 'keys', card: 'workflows', owner: 'keys' },
      { overlay: 'keys', card: 'huddle', owner: 'keys' },
      { overlay: 'keys', card: 'scorecard', owner: 'keys' },
    ];
    assert.equal(table.length, OVERLAYS.length * CARDS.length);
    for (const row of table) {
      assert.equal(keyOwner({ overlay: row.overlay, card: row.card }), row.owner, `${row.overlay} ${row.card}`);
    }
  });

  it('the patient card owns keys over an open menu and an open key list while other cards do not', () => {
    assert.equal(keyOwner({ overlay: 'menu', card: 'patient' }), 'patient');
    assert.equal(keyOwner({ overlay: 'keys', card: 'patient' }), 'patient');
    for (const card of ['ledger', 'daySheet', 'claims', 'reviews', 'reports', 'estimate', 'goodFaith', 'waitlist', 'export', 'recordBundle', 'intakeRequests', 'apiClients', 'integrations', 'perioHistory', 'patientMerge', 'tasks', 'dailyExceptions', 'workflows', 'huddle', 'scorecard'] as const) {
      assert.equal(keyOwner({ overlay: 'menu', card }), 'menu', card);
    }
  });

  it('a working overlay owns keys over every card', () => {
    for (const card of CARDS) assert.equal(keyOwner({ overlay: 'working', card }), 'working');
  });

  it('exactly one row is first for every snapshot and the rows are in the literal order', () => {
    assert.deepEqual(
      KEY_OWNERS.map((row) => row.owner),
      ['working', 'patient', 'ledger', 'daySheet', 'claims', 'reviews', 'reports', 'estimate', 'goodFaith', 'waitlist', 'export', 'recordBundle', 'intakeRequests', 'apiClients', 'integrations', 'perioHistory', 'patientMerge', 'tasks', 'dailyExceptions', 'workflows', 'huddle', 'scorecard', 'menu', 'keys', 'screen'],
    );
    for (const overlay of OVERLAYS) {
      for (const card of CARDS) {
        const snapshot: KeySnapshot = { overlay, card };
        const owner = keyOwner(snapshot);
        assert.equal(KEY_OWNERS.find((row) => row.when(snapshot))?.owner, owner);
        assert.equal(KEY_OWNERS.filter((row) => row.owner === owner).length, 1);
      }
    }
  });
});
