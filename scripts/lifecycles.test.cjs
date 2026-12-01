const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { spawnSync } = require('node:child_process');
const lifecycles = require('./lifecycles');

const SCHEMA = [
  'CREATE TABLE visit (',
  '  id TEXT PRIMARY KEY,',
  "  status TEXT NOT NULL CHECK (status IN ('a', 'b')),",
  "  kind TEXT CHECK (kind IN ('x', 'y'))",
  ');',
  'CREATE TABLE note (',
  '  id TEXT PRIMARY KEY,',
  '  state TEXT NOT NULL',
  "    CHECK (state IN ('p', 'q'))",
  ');',
  '',
].join('\n');
const RUST_MACHINE = ['pub fn transition() {}', 'pub fn allowed_actions() {}', 'pub mod inner {', '    pub fn step() {}', '}', ''].join('\n');
const RUST_TEST = ['#[test]', 'fn the_table_is_enumerated() {}', ''].join('\n');
const TS_MACHINE = ['export function transition() {}', 'export const allowedActions = () => [];', ''].join('\n');
const TS_TEST = ["it('the table is enumerated', () => {});", ''].join('\n');
const FILES = {
  'schema/prakari/schema.sql': SCHEMA,
  'src/visit.rs': RUST_MACHINE,
  'tests/it/visit.rs': RUST_TEST,
  'ui/src/lib/probe.ts': TS_MACHINE,
  'ui/src/lib/probe.test.ts': TS_TEST,
  'ui/src/lib/Label.svelte': "<p>{card.status === 'a' ? 'A' : 'B'}</p>\n",
  'ui/src/lib/Plain.svelte': "<p>{card.kind === 'x'}</p>\n",
  'src/other.rs': 'let sql = "SELECT 1 FROM visit WHERE status = ?1";\n',
  'src/reader.rs': 'let sql = "SELECT 1 FROM visit WHERE status = \'a\'";\n',
};
const SERVER_TEST = 'tests/it/visit.rs "the_table_is_enumerated"';
const UI_TEST = 'ui/src/lib/probe.test.ts "the table is enumerated"';
const line = (...cells) => cells.join('\t');
const SERVER_MACHINE = line('machine', 'visit', 'server', 'src/visit.rs', 'transition', SERVER_TEST, 'allowed_actions', 'visit.status');
const UI_MACHINE = line('machine', 'probe', 'ui', 'ui/src/lib/probe.ts', 'transition', UI_TEST, 'allowedActions', '-');
const GOOD_ROWS = [
  SERVER_MACHINE,
  UI_MACHINE,
  line('not-lifecycle', 'note.state', 'derived from two stored facts'),
  line('status-reader', 'ui/src/lib/Label.svelte', 'display'),
  line('status-reader', 'src/reader.rs', 'pending:L9'),
];

function workspace({ rows = GOOD_ROWS, files = {} } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'lifecycles-'));
  const all = { ...FILES, ...files, 'docs/lifecycles.tsv': ['# a comment', '', ...rows, ''].join('\n') };
  for (const [name, text] of Object.entries(all)) {
    if (text === null) continue;
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.writeFileSync(path.join(root, name), text);
  }
  return root;
}

const problems = (options) => lifecycles.check(workspace(options));
const without = (...needles) => GOOD_ROWS.filter((row) => !needles.some((needle) => row.includes(needle)));
const swap = (from, to) => GOOD_ROWS.map((row) => (row === from ? to : row));

test('a registry whose rows, files, symbols, tests and schema columns agree has no problems', () => {
  assert.deepEqual(problems(), []);
});

test('a machine row naming a missing file is reported', () => {
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace('src/visit.rs', 'src/gone.rs'));
  assert.deepEqual(problems({ rows }), ['machine visit: src/gone.rs does not exist']);
});

test('a machine row naming a transition symbol the file does not declare is reported', () => {
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\ttransition\t', '\tmove_state\t'));
  assert.deepEqual(problems({ rows }), ['machine visit: src/visit.rs does not declare move_state']);
});

test('a symbol written module::name is found only after that module line', () => {
  const inner = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\ttransition\t', '\tinner::step\t'));
  assert.deepEqual(problems({ rows: inner }), []);
  const before = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\ttransition\t', '\tinner::transition\t'));
  assert.deepEqual(problems({ rows: before }), ['machine visit: src/visit.rs does not declare inner::transition']);
  const noModule = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\ttransition\t', '\touter::transition\t'));
  assert.deepEqual(problems({ rows: noModule }), ['machine visit: src/visit.rs has no mod outer']);
});

test('a machine row naming an allowed-actions symbol the file does not declare is reported', () => {
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\tallowed_actions\t', '\toffered\t'));
  assert.deepEqual(problems({ rows }), ['machine visit: src/visit.rs does not declare offered']);
});

test('a dash for allowed actions needs a reason and a bare dash is reported', () => {
  const reasoned = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\tallowed_actions\t', '\t- no client acts\t'));
  assert.deepEqual(problems({ rows: reasoned }), []);
  const bare = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\tallowed_actions\t', '\t-\t'));
  assert.deepEqual(problems({ rows: bare }), ['machine visit: allowed actions "-" needs a reason after it']);
});

test('a table test that does not exist or is named by a prefix is reported', () => {
  const missing = swap(SERVER_MACHINE, SERVER_MACHINE.replace('the_table_is_enumerated', 'the_table'));
  assert.deepEqual(problems({ rows: missing }), ['machine visit: tests/it/visit.rs does not declare a test "the_table"']);
  const ui = swap(UI_MACHINE, UI_MACHINE.replace('the table is enumerated', 'the table'));
  assert.deepEqual(problems({ rows: ui }), ['machine probe: ui/src/lib/probe.test.ts does not declare a test "the table"']);
});

test('a table test field that is neither no-table-test nor a path and a quoted title is reported', () => {
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace(SERVER_TEST, 'later'));
  assert.deepEqual(problems({ rows }), ['machine visit: table test "later" is neither no-table-test nor path "title"']);
});

test('no-table-test is accepted and counted', () => {
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace(SERVER_TEST, 'no-table-test'));
  assert.deepEqual(problems({ rows }), []);
  assert.deepEqual(lifecycles.summarize(workspace({ rows })), { machines: 2, noTableTest: 1, notLifecycle: 1, statusReaders: 2, pending: 1 });
});

test('a server machine column that has no CHECK IN in the schema is reported and a ui machine must use a dash', () => {
  const column = swap(SERVER_MACHINE, SERVER_MACHINE.replace('visit.status', 'visit.gone'));
  assert.deepEqual(problems({ rows: column }), [
    'machine visit: column visit.gone has no CHECK ... IN in the schema',
    'schema column visit.status has a CHECK ... IN and is in neither a machine row nor a not-lifecycle row',
  ]);
  const ui = swap(UI_MACHINE, UI_MACHINE.replace('\t-', '\tvisit.status'));
  assert.deepEqual(problems({ rows: ui }), ['machine probe: a ui machine has no column and must say -']);
});

test('a machine may own several columns written as a comma list', () => {
  const schema = SCHEMA.replace("kind TEXT CHECK (kind IN ('x', 'y'))", "kind TEXT CHECK (kind IN ('x', 'y')), flow TEXT CHECK (flow IN ('m'))");
  const rows = swap(SERVER_MACHINE, SERVER_MACHINE.replace('visit.status', 'visit.status,visit.flow'));
  assert.deepEqual(problems({ rows, files: { 'schema/prakari/schema.sql': schema } }), []);
});

test('a schema column named status that has a CHECK IN in neither kind of row is reported', () => {
  const schema = SCHEMA + "CREATE TABLE gift (\n  status TEXT CHECK (status IN ('a', 'b'))\n);\n";
  assert.deepEqual(problems({ files: { 'schema/prakari/schema.sql': schema } }), [
    'schema column gift.status has a CHECK ... IN and is in neither a machine row nor a not-lifecycle row',
  ]);
});

test('every column name the rule covers is found, including a CHECK that allows null first and one added by ALTER TABLE', () => {
  const names = ['status', 'state', 'stage', 'flow', 'confirmation', 'record_state', 'delivery_state', 'review_state', 'x_status'];
  const lines = names.map((name, index) => `CREATE TABLE t${index} (\n  ${name} TEXT CHECK (${name} IS NULL OR ${name} IN ('a'))\n);`);
  lines.push("ALTER TABLE visit ADD COLUMN stage TEXT CHECK (stage IN ('a'));");
  const found = lifecycles.schemaChecks(lines.join('\n')).filter((check) => lifecycles.STATE_COLUMN.test(check.column)).map((check) => `${check.table}.${check.column}`);
  assert.deepEqual(found, ['t0.status', 't1.state', 't2.stage', 't3.flow', 't4.confirmation', 't5.record_state', 't6.delivery_state', 't7.review_state', 't8.x_status', 'visit.stage']);
});

test('a column whose name is not a state name, or a CHECK that is not an IN list, is not asked for', () => {
  const schema = "CREATE TABLE t (\n  kind TEXT CHECK (kind IN ('a')),\n  status TEXT CHECK (length(status) > 0),\n  hidden INTEGER CHECK (hidden IN (0, 1))\n);\n";
  assert.deepEqual(problems({ rows: without('visit', 'note'), files: { 'schema/prakari/schema.sql': schema } }), []);
});

test('a not-lifecycle row for a column that has no CHECK IN, or that a machine also owns, is reported', () => {
  const gone = [...GOOD_ROWS, line('not-lifecycle', 'visit.gone', 'was removed')];
  assert.deepEqual(problems({ rows: gone }), ['not-lifecycle visit.gone: no such CHECK ... IN column in the schema']);
  const both = [...GOOD_ROWS, line('not-lifecycle', 'visit.status', 'dormant')];
  assert.deepEqual(problems({ rows: both }), ['not-lifecycle visit.status: the column is also in a machine row']);
});

test('a ui file that compares a status and is not listed is reported with its first line', () => {
  const files = { 'ui/src/lib/Other.ts': "const a = 1;\nconst b = card.status !== 'cancelled';\n" };
  assert.deepEqual(problems({ files }), ['ui/src/lib/Other.ts:2 compares or lists a status but is not a status-reader row']);
});

test('a ui file that lists statuses in a constant array or a includes call is reported', () => {
  const list = { 'ui/src/lib/List.ts': "const FREE_STATUSES = ['cancelled', 'no-show'];\n" };
  assert.deepEqual(problems({ files: list }), ['ui/src/lib/List.ts:1 compares or lists a status but is not a status-reader row']);
  const includes = { 'ui/src/lib/Inc.ts': "const ok = ['a', 'b'].includes(visit.status);\n" };
  assert.deepEqual(problems({ files: includes }), ['ui/src/lib/Inc.ts:1 compares or lists a status but is not a status-reader row']);
  const record = { 'ui/src/lib/Map.ts': "const STATUS_LABEL: Record<string, string> = {\n  draft: 'Draft',\n};\n" };
  assert.deepEqual(problems({ files: record }), ['ui/src/lib/Map.ts:1 compares or lists a status but is not a status-reader row']);
});

test('http statuses, null checks, test files and a machine file are not status comparisons', () => {
  const files = {
    'ui/src/lib/Http.ts': 'if (error.status === 401) retry();\nif (error instanceof ApiError && error.status !== 409) stop();\nconst ok = typeof status === \'number\';\n',
    'ui/src/lib/Null.ts': 'const none = exam.stage === null;\nconst codes = [404, 409];\nconst LIST_CHANGED_STATUSES = [404, 409];\n',
    'ui/src/lib/Own.test.ts': "expect(card.status === 'a');\n",
    'ui/src/lib/probe.ts': TS_MACHINE + "const here = queue.status === 'sending';\n",
  };
  assert.deepEqual(problems({ files }), []);
});

test('the detector reads a status, stage, flow, confirmation or any name ending in state or status against a literal or a constant', () => {
  const hit = (text) => lifecycles.uiStatusLine(text);
  assert.equal(hit("a.status === 'x'"), true);
  assert.equal(hit('a.stage !== SENT'), true);
  assert.equal(hit("a.flow === 'seated'"), true);
  assert.equal(hit("a.confirmation === 'confirmed'"), true);
  assert.equal(hit("row.entry_state === 'reversed'"), true);
  assert.equal(hit("history.allergy_status !== 'has_allergies'"), true);
  assert.equal(hit("probe.state === 'sending'"), false);
  assert.equal(hit("const ROMAN_STAGES = ['I', 'II'];"), false);
  assert.equal(hit('a.status === other'), false);
  assert.equal(hit('a.status === 401'), false);
  assert.equal(hit('error.status === 401'), false);
  assert.equal(hit('error instanceof ApiError && error.status !== UNAUTHORIZED'), false);
  assert.equal(hit("typeof status === 'number'"), false);
  assert.equal(hit('a.statusLine === "x"'), false);
});

test('a listed ui reader that no longer compares a status is reported so the row is deleted', () => {
  const files = { 'ui/src/lib/Label.svelte': '<p>{card.title}</p>\n' };
  assert.deepEqual(problems({ files }), ['status-reader ui/src/lib/Label.svelte: the file no longer compares or lists a status; delete the row']);
});

test('a listed reader whose file is gone is reported', () => {
  const files = { 'ui/src/lib/Label.svelte': null };
  assert.deepEqual(problems({ files }), ['status-reader ui/src/lib/Label.svelte: the file does not exist']);
});

test('a rust file with a status literal in SQL that is not listed is reported', () => {
  const files = { 'src/leaky.rs': 'fn a() {}\nlet sql = "UPDATE visit SET status = \'a\' WHERE id = ?1";\n' };
  assert.deepEqual(problems({ files }), ['src/leaky.rs:2 has a status literal in SQL but is not a status-reader row']);
});

test('a rust status literal is found after a status, state, stage, flow, confirmation or _state name with =, <>, != or IN', () => {
  const hit = (text) => lifecycles.sqlStatusLine(text);
  assert.equal(hit("WHERE appointment.status = 'scheduled'"), true);
  assert.equal(hit("AND procedure.status <> 'entered_in_error'"), true);
  assert.equal(hit("AND delivery_state IN ('pending', 'failed')"), true);
  assert.equal(hit("AND person.record_state != 'active'"), true);
  assert.equal(hit("AND COALESCE(procedure.status, '') <> 'entered_in_error'"), true);
  assert.equal(hit("AND COALESCE(procedure.status, '') <> ?2"), false);
  assert.equal(hit("AND entry.state = '{standing}'"), false);
  assert.equal(hit("AND entry.state = '{STANDING}' AND x"), false);
  assert.equal(hit("AND entry.state = '{standing'"), true);
  assert.equal(hit('WHERE claim.status IN (?1, ?2)'), false);
  assert.equal(hit('WHERE status = ?1'), false);
  assert.equal(hit("WHERE kind = 'x'"), false);
  assert.equal(hit("    // status = 'a'"), false);
});

test('bound parameters, a lifecycle own module and tests are not status literals in SQL', () => {
  const files = {
    'src/visit.rs': RUST_MACHINE + 'let sql = "WHERE status = \'a\'";\n',
    'api/src/bound.rs': 'let sql = "WHERE status = ?1 AND state IN (?2, ?3)";\n',
    'tests/it/visit.rs': RUST_TEST + 'let sql = "WHERE status = \'a\'";\n',
  };
  assert.deepEqual(problems({ files }), []);
});

test('an api source file with a status literal is held to the same rule', () => {
  const files = { 'api/src/leaky.rs': "let sql = \"WHERE flow = 'seated'\";\n" };
  assert.deepEqual(problems({ files }), ['api/src/leaky.rs:1 has a status literal in SQL but is not a status-reader row']);
});

test('a crates source file with a status literal in SQL is held to the same rule', () => {
  for (const file of ['crates/rules/src/leaky.rs']) {
    const files = { [file]: "let sql = \"WHERE flow = 'seated'\";\n" };
    assert.deepEqual(problems({ files }), [`${file}:1 has a status literal in SQL but is not a status-reader row`]);
  }
});

test('a listed rust reader with no status literal is reported', () => {
  const files = { 'src/reader.rs': 'let sql = "WHERE status = ?1";\n' };
  assert.deepEqual(problems({ files }), ['status-reader src/reader.rs: the file no longer compares or lists a status; delete the row']);
});

test('a row with the wrong number of cells, an unknown kind or an empty cell is reported with its line', () => {
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, line('not-lifecycle', 'note.state')] }), ['registry line 8: not-lifecycle has 2 cells, expected 3']);
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, line('machin', 'x')] }), ['registry line 8: unknown row kind "machin"']);
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, line('status-reader', 'src/reader.rs', '')] }), ['registry line 8: status-reader has an empty cell']);
});

test('a machine side other than server or ui, and a file outside that side, are reported', () => {
  const side = swap(SERVER_MACHINE, SERVER_MACHINE.replace('\tserver\t', '\tdesktop\t'));
  assert.deepEqual(problems({ rows: side }), ['machine visit: side "desktop" is not server or ui']);
  const place = swap(UI_MACHINE, UI_MACHINE.replace('\tui\t', '\tserver\t'));
  assert.deepEqual(problems({ rows: place }).slice(0, 1), ['machine probe: server machine file ui/src/lib/probe.ts is not under src/ or crates/rules/src/ or api/src/']);
});

test('a machine, a not-lifecycle column or a status-reader file listed twice is reported', () => {
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, UI_MACHINE] }), ['machine probe is listed twice']);
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, line('not-lifecycle', 'note.state', 'again')] }), ['not-lifecycle note.state is listed twice']);
  assert.deepEqual(problems({ rows: [...GOOD_ROWS, line('status-reader', 'ui/src/lib/Label.svelte', 'display')] }), ['status-reader ui/src/lib/Label.svelte is listed twice']);
});

test('a status-reader reason must be display, projector or pending with a slice', () => {
  const rows = swap(line('status-reader', 'ui/src/lib/Label.svelte', 'display'), line('status-reader', 'ui/src/lib/Label.svelte', 'because'));
  assert.deepEqual(problems({ rows }), ['status-reader ui/src/lib/Label.svelte: reason "because" is not display, projector or pending:<slice>']);
  for (const reason of ['display', 'projector', 'pending:L9', 'display narrower than the server', 'pending:L9 waits for the claims card']) {
    const ok = swap(line('status-reader', 'ui/src/lib/Label.svelte', 'display'), line('status-reader', 'ui/src/lib/Label.svelte', reason));
    assert.deepEqual(problems({ rows: ok }), [], reason);
  }
});

test('the summary counts rows per kind, machines without a table test, and pending reasons across every kind', () => {
  const rows = [...GOOD_ROWS, line('not-lifecycle', 'visit.status', 'pending:L2 history')].filter((row) => row !== SERVER_MACHINE);
  assert.deepEqual(lifecycles.summarize(workspace({ rows })), { machines: 1, noTableTest: 0, notLifecycle: 2, statusReaders: 2, pending: 2 });
  assert.equal(lifecycles.summaryLine({ machines: 13, noTableTest: 4, notLifecycle: 9, statusReaders: 30, pending: 8 }), 'lifecycles 13 machines (4 without a table test) 9 not-lifecycle 30 status-readers (8 pending)');
});

test('the script prints one line per problem and exits 1, or the summary line and exits 0', () => {
  const good = spawnSync('node', [path.join(__dirname, 'lifecycles'), workspace()], { encoding: 'utf8' });
  assert.equal(good.status, 0);
  assert.equal(good.stdout.trim(), 'lifecycles 2 machines (0 without a table test) 1 not-lifecycle 2 status-readers (1 pending)');
  const bad = spawnSync('node', [path.join(__dirname, 'lifecycles'), workspace({ files: { 'src/leaky.rs': "x = \"status = 'a'\";\n", 'ui/src/lib/Other.ts': "a.status === 'b'\n" } })], { encoding: 'utf8' });
  assert.equal(bad.status, 1);
  assert.deepEqual(bad.stdout.trim().split('\n'), ['ui/src/lib/Other.ts:1 compares or lists a status but is not a status-reader row', 'src/leaky.rs:1 has a status literal in SQL but is not a status-reader row']);
});

test('the repository registry agrees with the schema, the sources and the tests it names', () => {
  assert.deepEqual(lifecycles.check(path.resolve(__dirname, '..')), []);
});
