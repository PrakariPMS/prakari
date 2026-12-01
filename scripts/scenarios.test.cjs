const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { spawnSync } = require('node:child_process');
const scenarios = require('./scenarios');

const HEADER = 'id\tstatus\ttests\tmissing\ttask';
const FEATURE_A = ['Feature: A', '', '  @smoke', '  @W1-01', '  Scenario: first', '    Given x', '', '  @W1-02', '  Scenario Outline: second', '    Given <x>', ''].join('\n');
const FEATURE_B = ['Feature: B', '', '    @W2b-01', '    Scenario: only', '      Given x', ''].join('\n');
const TEST_FILE = [
  "test('a named test', () => {});",
  "test('another named test', () => {});",
  "// test('only in a comment', () => {});",
  "test('a much longer name than its prefix', () => {});",
  'it.skip(`a backtick title`, () => {});',
  'test(',
  "  'a title on the next line',",
  '  () => {},',
  ');',
  "const text = \"test('only in a string', 1)\";",
  '',
].join('\n');
const RUST_FILE = [
  '// fn only_in_a_comment() {}',
  '#[test]',
  'fn a_real_rust_test() {}',
  '#[test]',
  'fn a_real_rust_test_with_a_longer_name() {}',
  'fn a_helper_without_an_attribute() {}',
  'pub fn a_pub_helper_without_an_attribute() {}',
  '#[tokio::test]',
  'async fn an_async_rust_test() {}',
  '#[tokio::test(flavor = "multi_thread")]',
  'async fn a_multi_thread_rust_test() {}',
  '#[cfg(unix)]',
  '#[test]',
  'fn a_test_under_a_cfg_attribute() {}',
  '#[test]',
  '#[ignore]',
  'fn a_test_with_ignore_below_it() {}',
  '#[cfg(unix)]',
  'fn a_helper_under_a_cfg_attribute() {}',
  '#[derive(Clone)]',
  'fn a_helper_under_a_derive() {}',
  '#[test]',
  'fn a_test_before_a_blank_line() {}',
  '',
  'fn a_helper_after_a_blank_line() {}',
  ''
].join('\n');
const DEFAULT_FILES = { 'ui/x.test.ts': TEST_FILE, 'tests/it/x.rs': RUST_FILE, 'ui/helper.ts': TEST_FILE, 'docs/note.test.ts': TEST_FILE };

function workspace({ features = { '01-a.feature': FEATURE_A, '02b-b.feature': FEATURE_B }, rows, files = DEFAULT_FILES }) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'scenarios-'));
  fs.mkdirSync(path.join(root, 'docs', 'behavior', 'features'), { recursive: true });
  for (const [name, text] of Object.entries(features)) fs.writeFileSync(path.join(root, 'docs', 'behavior', 'features', name), text);
  const map = ['# a comment', HEADER, ...rows].join('\n') + '\n';
  fs.writeFileSync(path.join(root, 'docs', 'behavior', 'scenario-map.tsv'), map);
  for (const [name, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.writeFileSync(path.join(root, name), text);
  }
  return root;
}

const row = (id, status, tests = '', missing = '', task = '-') => [id, status, tests, missing, task].join('\t');
const GOOD_ROWS = [row('W1-01', 'met', 'ui/x.test.ts "a named test"'), row('W1-02', 'missing', '', 'a step', 'PK-1'), row('W2b-01', 'partner', '', 'a service', 'PK-2')];

test('a workspace whose tags, rows and tests agree has no problems', () => {
  assert.deepEqual(scenarios.check(workspace({ rows: GOOD_ROWS })), []);
});

test('features are read with the id tag above each scenario and outline in any indentation', () => {
  const found = scenarios.readFeatures(workspace({ rows: GOOD_ROWS }));
  assert.deepEqual(found.map((s) => [s.file, s.ids, s.title]), [
    ['01-a.feature', ['W1-01'], 'first'],
    ['01-a.feature', ['W1-02'], 'second'],
    ['02b-b.feature', ['W2b-01'], 'only'],
  ]);
});

test('a scenario without an id tag is reported with its file and title', () => {
  const untagged = FEATURE_A.replace('  @W1-02\n', '');
  const root = workspace({ features: { '01-a.feature': untagged, '02b-b.feature': FEATURE_B }, rows: GOOD_ROWS });
  assert.deepEqual(scenarios.check(root), ['01-a.feature: scenario "second" has no id tag', 'map row W1-02 has no scenario']);
});

test('a scenario with two id tags is reported', () => {
  const doubled = FEATURE_A.replace('  @W1-02\n', '  @W1-02\n  @W1-03\n');
  const root = workspace({ features: { '01-a.feature': doubled, '02b-b.feature': FEATURE_B }, rows: [...GOOD_ROWS, row('W1-03', 'missing', '', 'x')] });
  assert.deepEqual(scenarios.check(root), ['01-a.feature: scenario "second" has 2 id tags (W1-02, W1-03)']);
});

test('an id used by two scenarios is reported once', () => {
  const clash = FEATURE_B.replace('@W2b-01', '@W1-01');
  const root = workspace({ features: { '01-a.feature': FEATURE_A, '01-b.feature': clash }, rows: GOOD_ROWS.slice(0, 2) });
  assert.deepEqual(scenarios.check(root), ['id W1-01 is used by 2 scenarios (01-a.feature, 01-b.feature)']);
});

test('a map row with no scenario is reported', () => {
  const root = workspace({ rows: [...GOOD_ROWS, row('W9-09', 'missing', '', 'x')] });
  assert.deepEqual(scenarios.check(root), ['map row W9-09 has no scenario']);
});

test('a scenario with no map row is reported', () => {
  const root = workspace({ rows: GOOD_ROWS.slice(0, 2) });
  assert.deepEqual(scenarios.check(root), ['scenario W2b-01 has no map row']);
});

test('a map id listed twice is reported', () => {
  const root = workspace({ rows: [...GOOD_ROWS, row('W1-02', 'missing', '', 'x')] });
  assert.deepEqual(scenarios.check(root), ['map id W1-02 is listed 2 times']);
});

test('a status outside the list is reported with the allowed values', () => {
  const root = workspace({ rows: [GOOD_ROWS[0], row('W1-02', 'done', '', 'x'), GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-02: status "done" is not one of met, core-only, partial, missing, partner, out, deferred']);
});

test('a met row and a core-only row must name a test', () => {
  const root = workspace({ rows: [row('W1-01', 'met'), row('W1-02', 'core-only'), GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-01: a met row names no test', 'map row W1-02: a core-only row names no test']);
});

test('a named test file that does not exist is reported', () => {
  const root = workspace({ rows: [row('W1-01', 'met', 'ui/gone.test.ts "a named test"'), GOOD_ROWS[1], GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-01: test file ui/gone.test.ts does not exist']);
});

test('a quoted title that is not in the named file is reported', () => {
  const root = workspace({ rows: [row('W1-01', 'met', 'ui/x.test.ts "a renamed test"'), GOOD_ROWS[1], GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-01: ui/x.test.ts does not declare a test "a renamed test"']);
});

test('a test entry that is not a path and a quoted title is reported', () => {
  const root = workspace({ rows: [row('W1-01', 'met', 'ui/x.test.ts a named test'), GOOD_ROWS[1], GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-01: test entry "ui/x.test.ts a named test" is not path "title"']);
});

test('several tests on one row are separated by space semicolon space and each is checked', () => {
  const tests = 'ui/x.test.ts "a named test" ; ui/x.test.ts "another named test" ; ui/x.test.ts "third"';
  const root = workspace({ rows: [row('W1-01', 'met', tests), GOOD_ROWS[1], GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-01: ui/x.test.ts does not declare a test "third"']);
});

test('a row that is not met may name tests and they are checked too', () => {
  const root = workspace({ rows: [GOOD_ROWS[0], row('W1-02', 'partial', 'ui/x.test.ts "gone"', 'a step'), GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map row W1-02: ui/x.test.ts does not declare a test "gone"']);
});

test('a row with the wrong number of columns is reported', () => {
  const root = workspace({ rows: [GOOD_ROWS[0], 'W1-02\tmissing\t\tx', GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ['map line 4 has 4 columns, expected 5', 'scenario W1-02 has no map row']);
});

const metWith = (tests) => scenarios.check(workspace({ rows: [row('W1-01', 'met', tests), GOOD_ROWS[1], GOOD_ROWS[2]] }));
const problemFor = (message) => [`map row W1-01: ${message}`];

test('an empty or one character title does not name a test', () => {
  assert.deepEqual(metWith('ui/x.test.ts ""'), problemFor('title "" is too short to name a test'));
  assert.deepEqual(metWith('ui/x.test.ts "a"'), problemFor('title "a" is too short to name a test'));
});

test('a path outside the repository or with a parent segment does not name a test', () => {
  assert.deepEqual(metWith('../../etc/hosts "localhost"'), problemFor('test file ../../etc/hosts is outside the repository'));
  assert.deepEqual(metWith('ui/../docs/note.test.ts "a named test"'), problemFor('test file ui/../docs/note.test.ts is outside the repository'));
  assert.deepEqual(metWith('/etc/hosts "localhost"'), problemFor('test file /etc/hosts is outside the repository'));
});

test('a file outside the directories whose change reruns the check does not name a test', () => {
  assert.deepEqual(metWith('docs/note.test.ts "a named test"'), problemFor('test file docs/note.test.ts is not under ui/, tests/it/, api/tests/'));
  assert.deepEqual(metWith('docs/behavior/scenario-map.tsv "W1-04"'), problemFor('test file docs/behavior/scenario-map.tsv is not under ui/, tests/it/, api/tests/'));
});

test('a file under a test directory that is not a test file does not name a test', () => {
  assert.deepEqual(metWith('ui/helper.ts "a named test"'), problemFor('ui/helper.ts is not a test file'));
});

test('a title that is only the start of a longer test name does not name a test', () => {
  assert.deepEqual(metWith('ui/x.test.ts "a much longer"'), problemFor('ui/x.test.ts does not declare a test "a much longer"'));
  assert.deepEqual(metWith('tests/it/x.rs "a_real_rust_test"'), []);
  assert.deepEqual(metWith('tests/it/x.rs "a_real_rust"'), problemFor('tests/it/x.rs does not declare a test "a_real_rust"'));
});

test('a title found only in a comment or a string does not name a test', () => {
  assert.deepEqual(metWith('ui/x.test.ts "only in a comment"'), problemFor('ui/x.test.ts does not declare a test "only in a comment"'));
  assert.deepEqual(metWith('ui/x.test.ts "only in a string"'), problemFor('ui/x.test.ts does not declare a test "only in a string"'));
  assert.deepEqual(metWith('tests/it/x.rs "only_in_a_comment"'), problemFor('tests/it/x.rs does not declare a test "only_in_a_comment"'));
});

test('a declaration with a skip modifier, a backtick title or the title on the next line names a test', () => {
  assert.deepEqual(metWith('ui/x.test.ts "a backtick title" ; ui/x.test.ts "a title on the next line" ; tests/it/x.rs "a_real_rust_test_with_a_longer_name"'), []);
});

test('a rust helper without a test attribute directly above it does not name a test', () => {
  for (const name of ['a_helper_without_an_attribute', 'a_pub_helper_without_an_attribute', 'a_helper_under_a_cfg_attribute', 'a_helper_under_a_derive', 'a_helper_after_a_blank_line']) {
    assert.deepEqual(metWith(`tests/it/x.rs "${name}"`), problemFor(`tests/it/x.rs does not declare a test "${name}"`));
  }
});

test('every rust test attribute form in use names a test', () => {
  for (const name of ['an_async_rust_test', 'a_multi_thread_rust_test', 'a_test_under_a_cfg_attribute', 'a_test_with_ignore_below_it', 'a_test_before_a_blank_line']) {
    assert.deepEqual(metWith(`tests/it/x.rs "${name}"`), []);
  }
});

test('a title with regular expression characters is matched literally', () => {
  assert.deepEqual(metWith('ui/x.test.ts "a.named test"'), problemFor('ui/x.test.ts does not declare a test "a.named test"'));
});

test('an id tag whose workflow is not the workflow of its file is reported', () => {
  const wrong = FEATURE_A.replace('@W1-02', '@W5-99');
  const root = workspace({ features: { '01-a.feature': wrong, '02b-b.feature': FEATURE_B }, rows: [GOOD_ROWS[0], row('W5-99', 'missing', '', 'x'), GOOD_ROWS[2]] });
  assert.deepEqual(scenarios.check(root), ["01-a.feature: id W5-99 does not belong to this file's workflow"]);
});

test('a perio safety tag in the plain perio file and a plain tag in the safety file are reported', () => {
  const root = workspace({
    features: { '13-p.feature': '@W13b-01\nScenario: a\n', '13b-s.feature': '@W13-01\nScenario: b\n' },
    rows: [row('W13b-01', 'missing', '', 'x'), row('W13-01', 'missing', '', 'x')],
    files: {},
  });
  assert.deepEqual(scenarios.check(root), ["13-p.feature: id W13b-01 does not belong to this file's workflow", "13b-s.feature: id W13-01 does not belong to this file's workflow"]);
});

const FILE_ROWS = [
  row('W1-01', 'met', 'ui/x.test.ts "a named test"'),
  row('W1-02', 'deferred', '', 'owner: not yet', 'PK-3'),
  row('W2b-01', 'out', '', 'voice'),
];

test('the table counts each status per file and the totals take partner, out and deferred off the target', () => {
  const root = workspace({ rows: FILE_ROWS });
  const report = scenarios.summarize(root);
  assert.deepEqual(report.files, [
    { file: '01-a', scenarios: 2, met: 1, 'core-only': 0, partial: 0, missing: 0, partner: 0, out: 0, deferred: 1 },
    { file: '02b-b', scenarios: 1, met: 0, 'core-only': 0, partial: 0, missing: 0, partner: 0, out: 1, deferred: 0 },
  ]);
  assert.deepEqual(report.totals, { file: 'total', scenarios: 3, met: 1, 'core-only': 0, partial: 0, missing: 0, partner: 0, out: 1, deferred: 1 });
  assert.equal(report.target, 1);
});

test('the printed table names the target as total minus partner, out and deferred and the met count against it', () => {
  const lines = scenarios.tableLines(scenarios.summarize(workspace({ rows: FILE_ROWS })));
  assert.match(lines[0], /^file\s+scenarios\s+met\s+core-only\s+partial\s+missing\s+partner\s+out\s+deferred$/);
  assert.match(lines[1], /^01-a\s+2\s+1\s+0\s+0\s+0\s+0\s+0\s+1$/);
  assert.match(lines[4], /^total\s+3\s+1\s+0\s+0\s+0\s+0\s+1\s+1$/);
  assert.deepEqual(lines.slice(5), ['target = total - partner - out - deferred = 1', 'met 1 of target 1']);
});

test('the script prints the table and exits 0 when the map agrees and prints one line per problem and exits 1 otherwise', () => {
  const good = spawnSync('node', [path.join(__dirname, 'scenarios'), workspace({ rows: FILE_ROWS })], { encoding: 'utf8' });
  assert.equal(good.status, 0);
  assert.match(good.stdout, /target = total - partner - out - deferred = 1/);
  const bad = spawnSync('node', [path.join(__dirname, 'scenarios'), workspace({ rows: [...FILE_ROWS, row('W9-09', 'missing', '', 'x')] })], { encoding: 'utf8' });
  assert.equal(bad.status, 1);
  assert.equal(bad.stdout.trim(), 'map row W9-09 has no scenario');
});

test('the repository map agrees with the feature files and the tests it names', () => {
  assert.deepEqual(scenarios.check(path.resolve(__dirname, '..')), []);
});
