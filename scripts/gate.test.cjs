const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');
const { spawnSync } = require('node:child_process');
const gate = require('./gate');

const LIFECYCLE_PATHS = ['src/', 'crates/', 'api/src/', 'schema/', 'ui/src/', 'tests/it/'];
const fixture = (name) => fs.readFileSync(path.join(__dirname, 'fixtures', name), 'utf8');

test('a rust only diff selects the cargo gates and the browser suite and nothing else', () => {
  assert.deepEqual(gate.selectGates(['src/charges.rs', 'docs/data-model.md']), { cargo: true, ui: false, uiUnit: false, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: true });
});

test('each rust path prefix selects the cargo gates', () => {
  for (const file of ['src/db.rs', 'api/src/app.rs', 'tests/it/money.rs', 'Cargo.toml', 'Cargo.lock', 'api/Cargo.toml', 'schema/prakari/schema.sql', 'docs/data-model.md', 'docs/backup-checklist.md', 'docs/interchange/v1/manifest.schema.json', '.cargo/config.toml']) {
    assert.equal(gate.selectGates([file]).cargo, true, file);
    assert.equal(gate.selectGates([file]).ui, false, file);
  }
});

test('each path the demo server is built from selects the browser suite without the ui gates', () => {
  for (const file of ['src/day_book.rs', 'api/src/app.rs', 'api/src/bin/prakari_admin.rs', 'schema/prakari/schema.sql', 'Cargo.toml', 'Cargo.lock', 'api/Cargo.toml', '.cargo/config.toml']) {
    assert.deepEqual(gate.selectGates([file]), { cargo: true, ui: false, uiUnit: false, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: LIFECYCLE_PATHS.some((prefix) => file.startsWith(prefix)) }, file);
  }
});

test('a change under crates selects the cargo gates, the browser suite and the lifecycles', () => {
  for (const file of ['crates/rules/src/lib.rs', 'crates/rules/src/visit_state.rs', 'crates/rules/Cargo.toml']) {
    assert.deepEqual(gate.selectGates([file]), { cargo: true, ui: false, uiUnit: false, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: true }, file);
  }
});

test('a change under tools selects only the cargo gates', () => {
  for (const file of ['tools/complexity/src/main.rs', 'tools/complexity/Cargo.toml']) {
    assert.deepEqual(gate.selectGates([file]), { cargo: true, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false }, file);
  }
});

test('the example that builds the browser suite database selects the browser suite', () => {
  assert.deepEqual(gate.selectGates(['api/examples/synthetic_office.rs']), { cargo: true, ui: false, uiUnit: false, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: false });
});

test('the fixture the browser and ui unit tests read selects both of them', () => {
  assert.deepEqual(gate.selectGates(['tests/fixtures/usability_nine.json']), { cargo: true, ui: false, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: false });
});

test('the demo source the ui unit tests read selects the ui unit tests and the browser suite but not the ui check', () => {
  assert.deepEqual(gate.selectGates(['src/demo.rs']), { cargo: true, ui: false, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: true });
});

test('the permissions source the ui unit tests read selects the ui unit tests and the browser suite but not the ui check', () => {
  assert.deepEqual(gate.selectGates(['src/permissions.rs']), { cargo: true, ui: false, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: true });
  assert.equal(gate.selectGates(['src/permissions.rs.bak']).uiUnit, false);
});

test('a report source under src/reports selects the ui unit tests and a lookalike path does not', () => {
  assert.deepEqual(gate.selectGates(['src/reports/production.rs']), { cargo: true, ui: false, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: true });
  assert.equal(gate.selectGates(['src/reportsx/a.rs']).uiUnit, false);
  assert.equal(gate.selectGates(['src/reports']).uiUnit, false);
});

test('other server source does not select the ui unit tests', () => {
  for (const file of ['src/day_book.rs', 'api/src/app.rs', 'schema/prakari/schema.sql', 'Cargo.lock', 'api/examples/synthetic_office.rs']) assert.equal(gate.selectGates([file]).uiUnit, false, file);
});

test('a diff the suites read nothing from does not select the browser suite', () => {
  const files = ['tests/it/money.rs', 'tests/common/mod.rs', 'api/tests/it/chart_commands.rs', 'docs/data-model.md', 'docs/backup-checklist.md', 'docs/design/permissions.md', 'docs/interchange/v1/manifest.schema.json', 'spec/money.md', 'scripts/gate', 'scripts/land.test.cjs'];
  for (const file of files) assert.equal(gate.selectGates([file]).browser, false, file);
});

test('a path that only starts like a server directory does not select the browser suite', () => {
  assert.equal(gate.selectGates(['api/srcs/a.rs', 'srcs/a.rs', 'schemas/a.sql', 'Cargo.toml.bak', 'tests/fixtures.json', 'api/examples2/a.rs']).browser, false);
  assert.equal(gate.selectGates(['src/demo.rs.bak', 'src/demos.rs']).uiUnit, false);
});

test('a rust tests only diff selects the cargo gates and not the browser suite', () => {
  assert.deepEqual(gate.selectGates(['tests/it/hours.rs', 'api/tests/it/day_book.rs']), { cargo: true, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: true, lifecycles: true });
});

test('a scripts only diff selects its unit tests and not the browser suite', () => {
  assert.deepEqual(gate.selectGates(['scripts/land']), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: true, desktop: false, scenarios: false, lifecycles: false });
});

test('a core only diff plans the cargo gates and then the browser suite without the ui gates', () => {
  const selection = gate.selectGates(['src/day_book.rs']);
  assert.deepEqual(gate.plan(selection), ['build', 'rules check', 'test', 'clippy', 'fmt', 'export-types', 'browser', 'lifecycles']);
});

test('a schema only diff plans the browser suite', () => {
  assert.deepEqual(gate.plan(gate.selectGates(['schema/prakari/schema.sql'])), ['build', 'rules check', 'test', 'clippy', 'fmt', 'export-types', 'browser', 'lifecycles']);
});

test('no browser still skips the browser suite a core only diff selects and says so', () => {
  const names = gate.plan(gate.selectGates(['src/day_book.rs']));
  const skipped = gate.runnerFor('browser', { noBrowser: true })('unused-log-dir');
  assert.ok(names.includes('browser'));
  assert.deepEqual(skipped, { name: 'browser', ok: true, lines: ['browser SKIPPED'] });
  assert.equal(gate.runnerFor('build', { noBrowser: true }), gate.runnerFor('build', { noBrowser: false }));
  assert.notEqual(gate.runnerFor('browser', { noBrowser: false }), gate.runnerFor('browser', { noBrowser: true }));
});

test('a ui only diff selects the ui gates and nothing else', () => {
  assert.deepEqual(gate.selectGates(['ui/src/App.svelte', 'spec/money.md']), { cargo: false, ui: true, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: true, lifecycles: true });
});

test('a diff touching rust and ui selects both', () => {
  assert.deepEqual(gate.selectGates(['ui/src/App.svelte', 'src/receipts.rs']), { cargo: true, ui: true, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: true, lifecycles: true });
});

test('a docs only diff selects no gate', () => {
  const files = ['docs/implementation.md', 'spec/money.md', '.claude/agents/task-verifier.md', 'CONTEXT.md'];
  assert.deepEqual(gate.selectGates(files), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false });
});

test('an empty diff selects no gate', () => {
  assert.deepEqual(gate.selectGates([]), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false });
});

test('a change to the gate script selects its own unit tests', () => {
  assert.deepEqual(gate.selectGates(['scripts/gate']), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: true, desktop: false, scenarios: false, lifecycles: false });
});

test('a scanned ui source diff plans gate self instead of scripts unit and no browser does not skip it', () => {
  const uiFilesChanged = ['ui/src/lib/menu/registry.test.ts'];
  assert.equal(gate.selectGates(uiFilesChanged).scripts, false);
  assert.equal(gate.selectGates(['ui/browser-tests/run.ts']).scripts, false);
  assert.deepEqual(gate.plan(gate.selectGates(uiFilesChanged), uiFilesChanged), ['ui check', 'ui unit', 'browser', 'gate self', 'scenarios', 'lifecycles']);
  const withDesktop = ['ui/src/lib/menu/registry.test.ts', 'desktop/src/main.js'];
  assert.deepEqual(gate.plan(gate.selectGates(withDesktop), withDesktop), ['ui check', 'ui unit', 'browser', 'desktop', 'gate self', 'scenarios', 'lifecycles']);
  assert.equal(typeof gate.runnerFor('gate self', { noBrowser: false }), 'function');
  assert.equal(gate.runnerFor('gate self', { noBrowser: true }), gate.runnerFor('gate self', { noBrowser: false }));
  assert.equal(gate.verdict([{ name: 'ui unit', ok: true }, { name: 'gate self', ok: false }]), 'GATE FAIL: gate self');
});

test('a scripts diff, a combined scripts and ui diff, or all plans scripts unit without gate self', () => {
  assert.deepEqual(gate.plan(gate.selectGates(['scripts/gate']), ['scripts/gate']), ['scripts unit']);
  assert.deepEqual(gate.plan(gate.selectGates(['scripts/land']), ['scripts/land']), ['scripts unit']);
  const both = ['ui/src/lib/menu/registry.test.ts', 'scripts/gate'];
  assert.deepEqual(gate.plan(gate.selectGates(both), both), ['ui check', 'ui unit', 'browser', 'scripts unit', 'scenarios', 'lifecycles']);
  assert.deepEqual(gate.plan(gate.selectGates([], { all: true }), []), [
    'build',
    'rules check',
    'test',
    'clippy',
    'fmt',
    'export-types',
    'ui check',
    'ui unit',
    'browser',
    'desktop',
    'scripts unit',
    'scenarios',
    'lifecycles',
  ]);
});

test('a svelte only or docs only diff plans neither scripts unit nor gate self', () => {
  const svelte = ['ui/src/lib/DayBook.svelte'];
  assert.deepEqual(gate.plan(gate.selectGates(svelte), svelte), ['ui check', 'ui unit', 'browser', 'scenarios', 'lifecycles']);
  const docs = ['docs/pitfalls.md'];
  assert.deepEqual(gate.plan(gate.selectGates(docs), docs), []);
});

test('a desktop only diff selects the desktop shell tests and nothing else', () => {
  assert.deepEqual(gate.selectGates(['desktop/src/main.js', 'docs/design/perio-charting.md']), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: false, desktop: true, scenarios: false, lifecycles: false });
  assert.deepEqual(gate.plan(gate.selectGates(['desktop/tests/unload-dialog.test.js'])), ['desktop']);
});

test('each desktop path selects the desktop shell tests and a path that only starts like it does not', () => {
  for (const file of ['desktop/package.json', 'desktop/package-lock.json', 'desktop/scripts/demo-server.js', 'desktop/tests/shell-harness.js']) assert.equal(gate.selectGates([file]).desktop, true, file);
  assert.equal(gate.selectGates(['desktops/a.js', 'ui/src/App.svelte', 'src/day_book.rs', 'scripts/gate']).desktop, false);
});

test('the desktop shell tests run after the browser suite and before the scripts unit tests', () => {
  assert.deepEqual(gate.plan(gate.selectGates(['ui/src/App.svelte', 'scripts/gate', 'desktop/src/main.js'])), ['ui check', 'ui unit', 'browser', 'desktop', 'scripts unit', 'scenarios', 'lifecycles']);
});

test('no browser does not skip the desktop shell tests', () => {
  assert.equal(gate.runnerFor('desktop', { noBrowser: true }), gate.runnerFor('desktop', { noBrowser: false }));
});

function desktopTree({ installed, binary, uiBuilt, uiModules }) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'gate-desktop-'));
  const make = (...parts) => fs.mkdirSync(path.join(root, ...parts), { recursive: true });
  make('desktop');
  make('ui');
  if (installed) make('desktop', 'node_modules', 'electron');
  if (binary) {
    make('desktop', 'node_modules', 'electron', 'dist');
    fs.writeFileSync(path.join(root, 'desktop', 'node_modules', 'electron', 'path.txt'), 'Electron');
    fs.writeFileSync(path.join(root, 'desktop', 'node_modules', 'electron', 'dist', 'Electron'), '');
  }
  if (uiBuilt) {
    make('ui', 'dist');
    fs.writeFileSync(path.join(root, 'ui', 'dist', 'index.html'), '');
  }
  if (uiModules) make('ui', 'node_modules');
  return root;
}

test('a tree without desktop node_modules fails the desktop gate naming the commands to run', () => {
  const root = desktopTree({ installed: false, binary: false, uiBuilt: true, uiModules: true });
  assert.deepEqual(gate.desktopSetupLines(root), ['desktop NOT RUN: desktop/node_modules is missing; run (cd desktop && npm ci) then node desktop/node_modules/electron/install.js']);
});

test('a tree without the electron binary fails the desktop gate naming the command to run', () => {
  const root = desktopTree({ installed: true, binary: false, uiBuilt: true, uiModules: true });
  assert.deepEqual(gate.desktopSetupLines(root), ['desktop NOT RUN: the electron binary is missing; run node desktop/node_modules/electron/install.js']);
});

test('a tree with neither a built ui nor ui node_modules fails the desktop gate naming the command to run', () => {
  const root = desktopTree({ installed: true, binary: true, uiBuilt: false, uiModules: false });
  assert.deepEqual(gate.desktopSetupLines(root), ['desktop NOT RUN: ui/dist is not built and ui/node_modules is missing; run (cd ui && npm ci)']);
});

test('a tree with electron and either a built ui or ui node_modules has nothing missing for the desktop gate', () => {
  assert.deepEqual(gate.desktopSetupLines(desktopTree({ installed: true, binary: true, uiBuilt: true, uiModules: false })), []);
  assert.deepEqual(gate.desktopSetupLines(desktopTree({ installed: true, binary: true, uiBuilt: false, uiModules: true })), []);
});

test('each path the behaviour map reads selects the scenario check and not the desktop tests', () => {
  for (const file of ['docs/behavior/scenario-map.tsv', 'docs/behavior/features/01-patient-intake-and-registration.feature', 'ui/browser-tests/recall.test.ts', 'tests/it/plans.rs', 'api/tests/it/booking.rs']) {
    const selection = gate.selectGates([file]);
    assert.equal(selection.scenarios, true, file);
    assert.equal(selection.desktop, false, file);
  }
  assert.deepEqual(gate.plan(gate.selectGates(['docs/behavior/scenario-map.tsv'])), ['scenarios']);
});

test('a path that only starts like a behaviour map path does not select the scenario check', () => {
  assert.equal(gate.selectGates(['docs/behavior-notes.md', 'docs/design/perio-charting.md', 'tests/fixtures/usability_nine.json', 'tests/common/mod.rs', 'api/src/app.rs', 'uix/a.ts']).scenarios, false);
});

test('no browser does not skip the scenario check', () => {
  assert.equal(gate.runnerFor('scenarios', { noBrowser: true }), gate.runnerFor('scenarios', { noBrowser: false }));
});

test('the scenario check passes on the repository map with one summary line', () => {
  const logDir = fs.mkdtempSync(path.join(os.tmpdir(), 'gate-scenarios-'));
  const result = gate.runnerFor('scenarios', {})(logDir);
  assert.equal(result.ok, true);
  assert.match(result.lines[0], /^scenarios 247 rows \d+ met of \d+ target$/);
});

test('each path the lifecycle registry reads selects the lifecycle check and not the desktop tests', () => {
  for (const file of ['docs/lifecycles.tsv', 'src/claims.rs', 'api/src/app.rs', 'schema/prakari/schema.sql', 'ui/src/App.svelte', 'ui/src/lib/menu/claims.ts', 'tests/it/claims.rs']) {
    const selection = gate.selectGates([file]);
    assert.equal(selection.lifecycles, true, file);
    assert.equal(selection.desktop, false, file);
  }
  assert.deepEqual(gate.plan(gate.selectGates(['docs/lifecycles.tsv'])), ['lifecycles']);
});

test('a path that only starts like a lifecycle registry path does not select the lifecycle check', () => {
  assert.equal(gate.selectGates(['docs/lifecycles.md', 'docs/lifecycles.tsv.bak', 'srcs/a.rs', 'api/tests/it/x.rs', 'api/examples/a.rs', 'tests/common/mod.rs', 'tests/fixtures/a.json', 'uix/src/a.ts', 'ui/browser-tests/a.test.ts', 'scripts/lifecycles']).lifecycles, false);
});

test('no browser does not skip the lifecycle check', () => {
  assert.equal(gate.runnerFor('lifecycles', { noBrowser: true }), gate.runnerFor('lifecycles', { noBrowser: false }));
});

test('the lifecycle check passes on the repository registry with one summary line', () => {
  const logDir = fs.mkdtempSync(path.join(os.tmpdir(), 'gate-lifecycles-'));
  const result = gate.runnerFor('lifecycles', {})(logDir);
  assert.equal(result.ok, true);
  assert.match(result.lines[0], /^lifecycles \d+ machines \(\d+ without a table test\) \d+ not-lifecycle \d+ status-readers \(\d+ pending\)$/);
});

test('a failing lifecycle check prints one line per problem then lifecycles FAILED', () => {
  const logDir = fs.mkdtempSync(path.join(os.tmpdir(), 'gate-lifecycles-'));
  const result = gate.lifecyclesResult(['a.ts:1 compares or lists a status but is not a status-reader row', 'b'], logDir);
  assert.deepEqual(result, { name: 'lifecycles', ok: false, lines: ['a.ts:1 compares or lists a status but is not a status-reader row', 'b', 'lifecycles FAILED'] });
});

test('all selects every gate whatever the diff', () => {
  assert.deepEqual(gate.selectGates([], { all: true }), { cargo: true, ui: true, uiUnit: true, browser: true, scripts: true, desktop: true, scenarios: true, lifecycles: true });
});

test('a path that only starts like a gate directory does not select it', () => {
  assert.deepEqual(gate.selectGates(['srcs/a.rs', 'uix/a.ts', 'testsuite/a.rs']), { cargo: false, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false });
});

test('cargo counts are listed per test binary and empty binaries are omitted', () => {
  assert.deepEqual(gate.parseCargoTest(fixture('cargo-pass.txt')), [
    { label: 'api unit', passed: 10, failed: 0, ignored: 0 },
    { label: 'api it', passed: 420, failed: 0, ignored: 0 },
    { label: 'prakari lib', passed: 6, failed: 0, ignored: 0 },
    { label: 'prakari it', passed: 2309, failed: 0, ignored: 0 },
  ]);
});

test('cargo counts report a failing binary and an ignored test', () => {
  assert.deepEqual(gate.parseCargoTest(fixture('cargo-fail-ignored.txt')), [
    { label: 'fx lib', passed: 1, failed: 0, ignored: 1 },
    { label: 'fx main', passed: 1, failed: 1, ignored: 0 },
  ]);
});

test('cargo output without any test result line parses to no binaries', () => {
  assert.deepEqual(gate.parseCargoTest('error: could not compile `prakari`\n'), []);
});

test('the cargo test gate line states pass, fail and ignored counts', () => {
  const binaries = gate.parseCargoTest(fixture('cargo-pass.txt'));
  assert.deepEqual(gate.cargoTestLines(binaries), [
    'cargo api unit 10 pass 0 fail 0 ignored',
    'cargo api it 420 pass 0 fail 0 ignored',
    'cargo prakari lib 6 pass 0 fail 0 ignored',
    'cargo prakari it 2309 pass 0 fail 0 ignored',
  ]);
});

test('the cargo test gate passes only with no failure and no ignored test', () => {
  assert.equal(gate.cargoTestOk(gate.parseCargoTest(fixture('cargo-pass.txt'))), true);
  assert.equal(gate.cargoTestOk(gate.parseCargoTest(fixture('cargo-fail-ignored.txt'))), false);
  assert.equal(gate.cargoTestOk([{ label: 'a it', passed: 3, failed: 0, ignored: 1 }]), false);
  assert.equal(gate.cargoTestOk([{ label: 'a it', passed: 3, failed: 1, ignored: 0 }]), false);
  assert.equal(gate.cargoTestOk([]), false);
});

test('clippy diagnostics are counted from a denied-warnings run and from a plain run', () => {
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-error.txt')), 1);
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-warning.txt')), 1);
  assert.equal(gate.countClippyDiagnostics('    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s\n'), 0);
});

test('node test counts read pass, fail and skipped from a clean run', () => {
  assert.deepEqual(gate.parseNodeTest(fixture('node-pass.txt')), { tests: 936, pass: 936, fail: 0, skipped: 0 });
});

test('node test counts read a failure and a skipped test', () => {
  assert.deepEqual(gate.parseNodeTest(fixture('node-fail.txt')), { tests: 3, pass: 1, fail: 1, skipped: 1 });
});

test('node test output without a summary parses to nothing', () => {
  assert.equal(gate.parseNodeTest('Error: Cannot find module\n'), null);
});

test('gate self output parses pass, failure and zero-test runs and rejects failure or zero tests', () => {
  const pass = gate.parseNodeTest(fixture('gate-self-pass.txt'));
  assert.deepEqual(pass, { tests: 67, pass: 67, fail: 0, skipped: 0 });
  assert.equal(gate.nodeTestOk(pass), true);
  const fail = gate.parseNodeTest(fixture('gate-self-fail.txt'));
  assert.deepEqual(fail, { tests: 68, pass: 67, fail: 1, skipped: 0 });
  assert.equal(gate.nodeTestOk(fail), false);
  const empty = gate.parseNodeTest(fixture('gate-self-empty.txt'));
  assert.deepEqual(empty, { tests: 0, pass: 0, fail: 0, skipped: 0 });
  assert.equal(gate.nodeTestOk(empty), false);
});

test('svelte check counts read files, errors and warnings', () => {
  assert.deepEqual(gate.parseSvelteCheck(fixture('svelte-pass.txt')), { files: 256, errors: 0, warnings: 0 });
  assert.deepEqual(gate.parseSvelteCheck(fixture('svelte-fail.txt')), { files: 257, errors: 1, warnings: 0 });
  assert.equal(gate.parseSvelteCheck('nothing here'), null);
});

test('browser counts read passed and failed files from the run summary', () => {
  assert.deepEqual(gate.parseBrowser(fixture('browser-pass.txt')), { passed: 2, failed: 0, files: 2 });
  assert.deepEqual(gate.parseBrowser(fixture('browser-fail.txt')), { passed: 1, failed: 1, files: 2 });
  assert.equal(gate.parseBrowser('build failed'), null);
});

test('a tree changed by export-types is detected even when it was already dirty', () => {
  const before = { status: ' M src/a.rs\n', diff: 'diff a\n+one\n' };
  assert.equal(gate.treeChanged(before, { status: ' M src/a.rs\n', diff: 'diff a\n+one\n' }), false);
  assert.equal(gate.treeChanged(before, { status: ' M src/a.rs\n M ui/src/types.ts\n', diff: 'diff a\n+one\n' }), true);
  assert.equal(gate.treeChanged(before, { status: ' M src/a.rs\n', diff: 'diff a\n+two\n' }), true);
});

test('the verdict passes when every gate is ok and names every failing gate otherwise', () => {
  assert.equal(gate.verdict([{ name: 'build', ok: true }, { name: 'clippy', ok: true }]), 'GATE PASS');
  assert.equal(
    gate.verdict([{ name: 'build', ok: true }, { name: 'clippy', ok: false }, { name: 'fmt', ok: false }]),
    'GATE FAIL: clippy, fmt',
  );
});

test('a run with no gate selected passes and says nothing ran', () => {
  assert.deepEqual(gate.plan({ cargo: false, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false }), []);
  assert.deepEqual(gate.noGateLines(['docs/implementation.md']), ['no gates: the diff touches nothing outside docs and specs', 'GATE PASS']);
});

test('the plan lists the cargo gates in order, the isolated rules check right after build and the export-types check last', () => {
  assert.deepEqual(gate.plan({ cargo: true, ui: false, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false }), [
    'build',
    'rules check',
    'test',
    'clippy',
    'fmt',
    'export-types',
  ]);
});

test('a plan runs each ui gate only for the input it reads', () => {
  assert.deepEqual(gate.plan({ cargo: false, ui: false, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: false }), ['ui unit', 'browser']);
  assert.deepEqual(gate.plan({ cargo: false, ui: true, uiUnit: false, browser: false, scripts: false, desktop: false, scenarios: false, lifecycles: false }), ['ui check']);
});

test('the plan runs the ui gates then the browser suite', () => {
  assert.deepEqual(gate.plan({ cargo: false, ui: true, uiUnit: true, browser: true, scripts: false, desktop: false, scenarios: false, lifecycles: false }), ['ui check', 'ui unit', 'browser']);
});

test('arguments accept all, no-browser, browser-smoke and browser-file and reject invalid combinations', () => {
  assert.deepEqual(gate.parseArgs([]), { all: false, noBrowser: false, browserSmoke: false, browserFiles: [] });
  assert.deepEqual(gate.parseArgs(['--all', '--no-browser']), { all: true, noBrowser: true, browserSmoke: false, browserFiles: [] });
  assert.deepEqual(gate.parseArgs(['--browser-smoke']), { all: false, noBrowser: false, browserSmoke: true, browserFiles: [] });
  assert.deepEqual(gate.parseArgs(['--browser-file', 'keyboard-tasks.test.ts', '--browser-file', 'a.test.ts,b.test.ts']), {
    all: false,
    noBrowser: false,
    browserSmoke: false,
    browserFiles: ['keyboard-tasks.test.ts', 'a.test.ts', 'b.test.ts'],
  });
  assert.throws(() => gate.parseArgs(['--fast']), /usage/);
  assert.throws(() => gate.parseArgs(['--browser-file']), /usage/);
  assert.throws(() => gate.parseArgs(['--no-browser', '--browser-smoke']), /usage/);
  assert.throws(() => gate.parseArgs(['--no-browser', '--browser-file', 'a.test.ts']), /usage/);
});

test('browserArgs resolves smoke and targeted files and every smoke file exists', () => {
  assert.deepEqual(gate.browserArgs({}), []);
  assert.deepEqual(gate.browserArgs({ browserSmoke: true }), gate.BROWSER_SMOKE_FILES);
  assert.deepEqual(
    gate.browserArgs({ browserFiles: ['keyboard-tasks.test.ts', 'ui/browser-tests/command-bar.test.ts', 'browser-tests/environment.test.ts'] }),
    ['browser-tests/keyboard-tasks.test.ts', 'browser-tests/command-bar.test.ts', 'browser-tests/environment.test.ts'],
  );
  assert.equal(gate.selectGates([], { browserSmoke: true }).browser, true);
  assert.equal(gate.selectGates([], { browserFiles: ['keyboard-tasks.test.ts'] }).browser, true);
  for (const file of gate.BROWSER_SMOKE_FILES) {
    assert.equal(fs.existsSync(path.join(REPO_ROOT, 'ui', file)), true, file);
  }
});

test('scheduleLanes keeps cargo build steps serialized while running independent checks in parallel', () => {
  assert.deepEqual(
    gate.scheduleLanes(['ui check', 'ui unit', 'browser', 'desktop', 'gate self', 'scenarios', 'lifecycles']),
    [['browser', 'desktop'], ['ui check'], ['ui unit'], ['gate self'], ['scenarios'], ['lifecycles']],
  );
  assert.deepEqual(
    gate.scheduleLanes(['build', 'rules check', 'test', 'clippy', 'fmt', 'export-types', 'ui check', 'ui unit', 'browser', 'scripts unit', 'scenarios', 'lifecycles']),
    [
      ['build', 'rules check', 'test', 'clippy', 'export-types', 'browser'],
      ['fmt'],
      ['ui check'],
      ['ui unit'],
      ['scripts unit'],
      ['scenarios'],
      ['lifecycles'],
    ],
  );
});

test('executePlan runs independent lanes concurrently and prints results in canonical plan order', async () => {
  const names = ['ui check', 'ui unit', 'scenarios', 'lifecycles'];
  const printed = [];
  const delays = { 'ui check': 90, 'ui unit': 20, scenarios: 10, lifecycles: 5 };
  const started = performance.now();
  const results = await gate.executePlan(
    names,
    async (name) => {
      await new Promise((resolve) => setTimeout(resolve, delays[name]));
      return { name, ok: true, lines: [`${name} ok`] };
    },
    (result) => printed.push(result.name),
  );
  const elapsed = performance.now() - started;
  assert.deepEqual(printed, names);
  assert.deepEqual(results.map((r) => r.name), names);
  assert.ok(elapsed < 170, `expected parallel execution (<170ms), took ${elapsed.toFixed(1)}ms`);
});

test('a skipped browser suite is reported as skipped and does not fail the gate', () => {
  assert.deepEqual(gate.skippedBrowserResult(), { name: 'browser', ok: true, lines: ['browser SKIPPED'] });
});

test('a skipped node test fails the unit gate like a broken one', () => {
  assert.equal(gate.nodeTestOk(gate.parseNodeTest(fixture('node-pass.txt'))), true);
  assert.equal(gate.nodeTestOk({ tests: 3, pass: 2, fail: 0, skipped: 1 }), false);
  assert.equal(gate.nodeTestOk({ tests: 3, pass: 2, fail: 1, skipped: 0 }), false);
  assert.equal(gate.nodeTestOk({ tests: 0, pass: 0, fail: 0, skipped: 0 }), false);
});

test('a command output keeps stdout and stderr in the order they were written', () => {
  const outcome = gate.run('sh', ['-c', 'echo first; echo second >&2; echo third'], __dirname);
  assert.deepEqual(outcome, { status: 0, text: 'first\nsecond\nthird\n' });
});

const REPO_ROOT = path.resolve(__dirname, '..');
const SCANNED_DIRS = ['src', 'crates', 'tests', 'api'];

function rustFiles(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === 'target' ? [] : rustFiles(full);
    return entry.name.endsWith('.rs') ? [full] : [];
  });
}

function filesReadByRust() {
  const found = new Set();
  for (const dir of SCANNED_DIRS) {
    for (const file of rustFiles(path.join(REPO_ROOT, dir))) {
      const source = fs.readFileSync(file, 'utf8');
      for (const match of source.matchAll(/include_(?:str|bytes)!\("([^"]+)"\)/g)) {
        found.add(path.relative(REPO_ROOT, path.resolve(path.dirname(file), match[1])));
      }
      for (const match of source.matchAll(/"\/?(docs\/[^"]+\.\w+)"/g)) found.add(match[1]);
    }
  }
  return [...found];
}

function git(cwd, ...args) {
  const outcome = spawnSync('git', args, { cwd, encoding: 'utf8' });
  assert.equal(outcome.status, 0, outcome.stderr);
  return outcome.stdout;
}

test('every file the rust sources include or read selects the cargo gates', () => {
  const inputs = filesReadByRust();
  assert.ok(inputs.includes('docs/data-model.md'));
  assert.ok(inputs.includes('docs/backup-checklist.md'));
  assert.ok(inputs.includes('schema/prakari/schema.sql'));
  const unselected = inputs.filter((file) => !gate.selectGates([file]).cargo);
  assert.deepEqual(unselected, []);
});

test('a rust file moved out of src is still listed as a changed path', () => {
  const repo = fs.mkdtempSync(path.join(os.tmpdir(), 'gate-moved-'));
  git(repo, 'init', '-q', '-b', 'main');
  git(repo, 'config', 'user.email', 'a@b.c');
  git(repo, 'config', 'user.name', 'a');
  fs.mkdirSync(path.join(repo, 'src'));
  fs.mkdirSync(path.join(repo, 'docs'));
  fs.writeFileSync(path.join(repo, 'src', 'a.rs'), 'pub fn a() -> u8 {\n    1\n}\n'.repeat(20));
  git(repo, 'add', '-A');
  git(repo, 'commit', '-q', '-m', 'one');
  git(repo, 'mv', 'src/a.rs', 'docs/a.rs');
  const files = gate.changedFiles(repo);
  assert.deepEqual(files.sort(), ['docs/a.rs', 'src/a.rs']);
  assert.equal(gate.selectGates(files).cargo, true);
});

test('a branch with no diff against main says so instead of passing silently', () => {
  assert.deepEqual(gate.noGateLines([]), ['no diff against main; use --all']);
});

const UI_DIRECTORY = path.join(REPO_ROOT, 'ui');
const UI_UNIT_FILE = /^ui\/(src\/.*\.test\.ts|browser-tests\/[^/]*\.unit\.test\.ts)$/;
const NOT_INPUTS = /^(ui(\/|$)|target\/)/;

function uiFiles(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return ['node_modules', 'dist', 'test-results'].includes(entry.name) ? [] : uiFiles(full);
    return /\.(ts|js|sh)$/.test(entry.name) ? [full] : [];
  });
}

function readsOutsideUi() {
  const found = [];
  for (const file of uiFiles(UI_DIRECTORY)) {
    const source = fs.readFileSync(file, 'utf8');
    const reader = path.relative(REPO_ROOT, file);
    const resolveFrom = (...segments) => path.relative(REPO_ROOT, path.resolve(path.dirname(file), ...segments));
    for (const match of source.matchAll(/new URL\('([^']+)', import\.meta\.url\)/g)) found.push({ reader, input: resolveFrom(match[1]) });
    for (const match of source.matchAll(/new URL\(`([^`]+)`, import\.meta\.url\)/g)) {
      const [prefix, rest] = match[1].split('${');
      const resolved = resolveFrom(prefix);
      found.push({ reader, input: rest === undefined ? resolved : `${resolved}/` });
    }
    for (const match of source.matchAll(/join\(import\.meta\.dirname((?:, '[^']+')+)\)/g)) {
      found.push({ reader, input: resolveFrom(...[...match[1].matchAll(/'([^']+)'/g)].map((part) => part[1])) });
    }
    for (const match of source.matchAll(/--example (\w+)/g)) found.push({ reader, input: 'api/examples/' + match[1] + '.rs' });
  }
  return found.filter((read) => !NOT_INPUTS.test(read.input));
}

test('every file outside ui that the ui sources and browser harness read selects the suite that reads it', () => {
  const reads = readsOutsideUi();
  const inputs = reads.map((read) => read.input);
  for (const known of ['tests/fixtures/usability_nine.json', 'src/demo.rs', 'src/permissions.rs', 'src/reports/', 'api/examples/synthetic_office.rs']) assert.ok(inputs.includes(known), known);
  const unselected = reads.filter((read) => {
    const selection = gate.selectGates([read.input]);
    return !selection.browser || (UI_UNIT_FILE.test(read.reader) && !selection.uiUnit);
  });
  assert.deepEqual(unselected, []);
});

test('isScannedUiSource matches every file uiFiles scans and rejects excluded or non-scanned paths', () => {
  const scanned = uiFiles(UI_DIRECTORY).map((file) => path.relative(REPO_ROOT, file));
  assert.ok(scanned.length > 0);
  assert.deepEqual(scanned.filter((file) => !gate.isScannedUiSource(file)), []);
  for (const excluded of ['ui/node_modules/x.ts', 'ui/dist/x.js', 'ui/test-results/x.sh', 'ui/src/sub/node_modules/x.ts', 'ui/src/lib/Foo.svelte', 'scripts/gate']) {
    assert.equal(gate.isScannedUiSource(excluded), false, excluded);
  }
});

test('stripAnsi leaves plain text unchanged and removes SGR colours, bold, reset, 256-colour, truecolour and OSC hyperlinks', () => {
  assert.equal(gate.stripAnsi(''), '');
  assert.equal(gate.stripAnsi('plain text 123 !@#'), 'plain text 123 !@#');
  assert.equal(gate.stripAnsi('\x1b[34mℹ tests 72\x1b[39m'), 'ℹ tests 72');
  assert.equal(gate.stripAnsi('\x1b[1m\x1b[33mwarning\x1b[0m\x1b[1m: unneeded return\x1b[0m'), 'warning: unneeded return');
  assert.equal(gate.stripAnsi('\x1b[38;5;208morange\x1b[48;5;17mbg\x1b[0m'), 'orangebg');
  assert.equal(gate.stripAnsi('\x1b[38;2;255;128;0mrgb\x1b[48;2;1;2;3mbg\x1b[0m'), 'rgbbg');
  assert.equal(gate.stripAnsi('\x1b[38:2:255:128:0mcolon\x1b[0m'), 'colon');
  assert.equal(gate.stripAnsi('\x1b]8;;https://example.com\x07link\x1b]8;;\x07'), 'link');
  assert.equal(gate.stripAnsi('\x1b]8;id=1;https://example.com\x1b\\link\x1b]8;;\x1b\\'), 'link');
});

test('stripAnsi leaves a lone ESC or unterminated escape sequence as is', () => {
  assert.equal(gate.stripAnsi('\x1b'), '\x1b');
  assert.equal(gate.stripAnsi('before\x1bafter'), 'before\x1bafter');
  assert.equal(gate.stripAnsi('before\x1b[123'), 'before\x1b[123');
  assert.equal(gate.stripAnsi('before\x1b]8;;https://example.com'), 'before\x1b]8;;https://example.com');
});

test('stripAnsi finishes a 1 MB line without catastrophic backtracking', () => {
  const cases = [
    { input: `\x1b[32m${'a'.repeat(1024 * 1024)}\x1b[0m`, expected: 'a'.repeat(1024 * 1024) },
    { input: '\x1b[0'.repeat(350000), expected: '\x1b[0'.repeat(350000) },
    { input: `\x1b[${'1;'.repeat(524288)}`, expected: `\x1b[${'1;'.repeat(524288)}` },
    { input: `\x1b]${'a'.repeat(1024 * 1024)}`, expected: `\x1b]${'a'.repeat(1024 * 1024)}` },
  ];
  for (const entry of cases) {
    const started = performance.now();
    const actual = gate.stripAnsi(entry.input);
    const elapsedMs = performance.now() - started;
    assert.equal(actual, entry.expected);
    assert.ok(elapsedMs < 500, `stripAnsi took ${elapsedMs.toFixed(1)} ms`);
  }
});

test('node test parser gives the same counts on forced-colour pass and fail fixtures as on plain output', () => {
  const pass = gate.parseNodeTest(fixture('node-test-forced-color.txt'));
  assert.deepEqual(pass, { tests: 72, pass: 72, fail: 0, skipped: 0 });
  assert.equal(gate.nodeTestOk(pass), true);
  const fail = gate.parseNodeTest(fixture('node-fail-forced-color.txt'));
  assert.deepEqual(fail, gate.parseNodeTest(fixture('node-fail.txt')));
  assert.deepEqual(fail, { tests: 3, pass: 1, fail: 1, skipped: 1 });
  assert.equal(gate.nodeTestOk(fail), false);
});

test('cargo test parser gives the same counts on forced-colour pass and fail-ignored fixtures as on plain output', () => {
  const pass = gate.parseCargoTest(fixture('cargo-pass-forced-color.txt'));
  assert.deepEqual(pass, [{ label: 'prakari_rules lib', passed: 12, failed: 0, ignored: 0 }]);
  assert.equal(gate.cargoTestOk(pass), true);
  const fail = gate.parseCargoTest(fixture('cargo-fail-ignored-forced-color.txt'));
  assert.deepEqual(fail, gate.parseCargoTest(fixture('cargo-fail-ignored.txt')));
  assert.deepEqual(fail, [
    { label: 'fx lib', passed: 1, failed: 0, ignored: 1 },
    { label: 'fx main', passed: 1, failed: 1, ignored: 0 },
  ]);
  assert.equal(gate.cargoTestOk(fail), false);
});

test('clippy diagnostic counter gives the same counts on forced-colour pass, warning and error fixtures as on plain output', () => {
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-pass-forced-color.txt')), 0);
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-warning-forced-color.txt')), gate.countClippyDiagnostics(fixture('clippy-warning.txt')));
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-warning-forced-color.txt')), 1);
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-error-forced-color.txt')), gate.countClippyDiagnostics(fixture('clippy-error.txt')));
  assert.equal(gate.countClippyDiagnostics(fixture('clippy-error-forced-color.txt')), 1);
});

test('svelte check and browser parsers strip ANSI sequences before matching', () => {
  const colouredSveltePass = fixture('svelte-pass.txt').replace('COMPLETED', '\x1b[32mCOMPLETED\x1b[0m');
  const colouredSvelteFail = fixture('svelte-fail.txt').replace('COMPLETED', '\x1b[31mCOMPLETED\x1b[0m');
  assert.deepEqual(gate.parseSvelteCheck(colouredSveltePass), gate.parseSvelteCheck(fixture('svelte-pass.txt')));
  assert.deepEqual(gate.parseSvelteCheck(colouredSvelteFail), gate.parseSvelteCheck(fixture('svelte-fail.txt')));
  const colouredBrowserPass = fixture('browser-pass.txt').replace(/^(\d+ passed,.*)$/m, '\x1b[32m$1\x1b[0m');
  const colouredBrowserFail = fixture('browser-fail.txt').replace(/^(\d+ passed,.*)$/m, '\x1b[31m$1\x1b[0m');
  assert.deepEqual(gate.parseBrowser(colouredBrowserPass), gate.parseBrowser(fixture('browser-pass.txt')));
  assert.deepEqual(gate.parseBrowser(colouredBrowserFail), gate.parseBrowser(fixture('browser-fail.txt')));
});

test('run spawns children with NO_COLOR=1 and CARGO_TERM_COLOR=never, without FORCE_COLOR or CLICOLOR_FORCE, preserving every other variable', () => {
  const parentEnv = { ...process.env, FORCE_COLOR: '1', CLICOLOR_FORCE: '1', CARGO_TERM_COLOR: 'always', GATE_TEST_ALPHA: 'one', GATE_TEST_BETA: 'two' };
  delete parentEnv.NO_COLOR;
  const driver = spawnSync(
    process.execPath,
    ['-e', 'const gate = require("./gate"); const out = gate.run(process.execPath, ["-e", "process.stdout.write(JSON.stringify(process.env))"], __dirname); process.stdout.write(JSON.stringify(out));'],
    { cwd: __dirname, env: parentEnv, encoding: 'utf8' },
  );
  assert.equal(driver.status, 0, driver.stderr);
  const outcome = JSON.parse(driver.stdout);
  assert.equal(outcome.status, 0);
  const childEnv = JSON.parse(outcome.text);
  assert.equal(childEnv.NO_COLOR, '1');
  assert.equal(childEnv.CARGO_TERM_COLOR, 'never');
  assert.equal('FORCE_COLOR' in childEnv, false);
  assert.equal('CLICOLOR_FORCE' in childEnv, false);
  assert.equal(childEnv.GATE_TEST_ALPHA, 'one');
  assert.equal(childEnv.GATE_TEST_BETA, 'two');
  const shellManaged = new Set(['FORCE_COLOR', 'CLICOLOR_FORCE', 'NO_COLOR', 'CARGO_TERM_COLOR', 'PWD', 'OLDPWD', 'SHLVL', '_']);
  for (const [key, value] of Object.entries(parentEnv)) {
    if (shellManaged.has(key)) continue;
    assert.equal(childEnv[key], value, key);
  }
});

test('gate passes PRAKARI_TEST_WAIT_MS through and does not invent one', () => {
  const runChild = (env) => {
    const driver = spawnSync(
      process.execPath,
      ['-e', 'const gate = require("./gate"); const out = gate.run(process.execPath, ["-e", "process.stdout.write(JSON.stringify(process.env))"], __dirname); process.stdout.write(JSON.stringify(out));'],
      { cwd: __dirname, env, encoding: 'utf8' },
    );
    assert.equal(driver.status, 0, driver.stderr);
    const outcome = JSON.parse(driver.stdout);
    assert.equal(outcome.status, 0);
    return JSON.parse(outcome.text);
  };
  const set = { ...process.env, PRAKARI_TEST_WAIT_MS: '22000' };
  assert.equal(runChild(set).PRAKARI_TEST_WAIT_MS, '22000');
  const unset = { ...process.env };
  delete unset.PRAKARI_TEST_WAIT_MS;
  assert.equal('PRAKARI_TEST_WAIT_MS' in runChild(unset), false);
});
