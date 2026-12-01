import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer, type AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, before, beforeEach, it } from 'node:test';

import type { DayBookPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { TEST_LOGIN, TEST_PASSWORD } from './credentials.ts';
import { originOf, serverBinary, startTrackedServer, waitForUrl, type TrackedServer } from './demo-office.ts';
import { stopServers } from './shutdown.ts';

const PRACTICE = '01JE0000000000000000000001';
const OFFICE = '01JE0000000000000000000003';
const OP_ONE = '01JE0000000000000000000021';
const NOTE_LANE_CALLS = '01JE0000000000000000000019';
const NOTE_LANE_REMINDERS = '01JE0000000000000000000023';
const PROVIDER = '01JE0000000000000000000030';
const VISIT_TYPE = '01JE0000000000000000000040';
const CHAIR_PERSON = '01JE0000000000000000000051';
const CHAIR_PATIENT = '01JE0000000000000000000052';
const CHAIR_CHART = '01JE0000000000000000000053';
const NOTE_PERSON = '01JE0000000000000000000061';
const NOTE_PATIENT = '01JE0000000000000000000062';
const NOTE_CHART = '01JE0000000000000000000063';

const uiDir = join(import.meta.dirname, '..');
const repoRoot = join(uiDir, '..');
const targetDebug = join(resolve(repoRoot, process.env.CARGO_TARGET_DIR ?? 'target'), 'debug');

function freePort(): Promise<number> {
  return new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = (server.address() as AddressInfo).port;
      server.close((error) => (error ? reject(error) : resolvePort(port)));
    });
  });
}

function runTool(command: string, args: string[], input?: string): void {
  const outcome = spawnSync(command, args, {
    cwd: repoRoot,
    encoding: 'utf8',
    input,
    timeout: 120_000,
  });
  if (outcome.error) throw outcome.error;
  assert.equal(
    outcome.status,
    0,
    `${command} ${args.join(' ')} exited ${outcome.status}\n${outcome.stdout}\n${outcome.stderr}`,
  );
}

function runSyntheticOffice(dbPath: string): void {
  if (process.env.PRAKARI_SKIP_BUILD === '1') {
    runTool(join(targetDebug, 'examples', 'synthetic_office'), [dbPath]);
    return;
  }
  runTool('cargo', ['run', '-q', '-p', 'api', '--example', 'synthetic_office', '--', dbPath]);
}

function runAdmin(args: string[], input?: string): void {
  if (process.env.PRAKARI_SKIP_BUILD === '1') {
    runTool(join(targetDebug, 'prakari-admin'), args, input);
    return;
  }
  runTool('cargo', ['run', '-q', '-p', 'api', '--bin', 'prakari-admin', '--', ...args], input);
}

function seedFixture(dbPath: string): void {
  runSyntheticOffice(dbPath);
  runAdmin(
    ['create-user', '--db', dbPath, '--login', TEST_LOGIN, '--name', 'Dana Front', '--template', 'fd'],
    `${TEST_PASSWORD}\n`,
  );

  const db = new DatabaseSync(dbPath);
  try {
    db.exec('PRAGMA foreign_keys = ON');
    const hours = db.prepare(
      'INSERT INTO availability_rule (office_id, weekday, start_time, end_time, effective_from) VALUES (?, ?, ?, ?, ?)',
    );
    for (let weekday = 0; weekday < 7; weekday += 1) {
      hours.run(OFFICE, weekday, '08:00', '17:00', '2020-01-01');
    }
    db.prepare('INSERT INTO operatory (id, office_id, name, kind) VALUES (?, ?, ?, ?)').run(
      NOTE_LANE_CALLS,
      OFFICE,
      'Calls',
      'note_lane',
    );
    db.prepare('INSERT INTO operatory (id, office_id, name, kind) VALUES (?, ?, ?, ?)').run(
      NOTE_LANE_REMINDERS,
      OFFICE,
      'Reminders',
      'note_lane',
    );
    db.prepare('INSERT INTO provider (id, practice_id, name, provider_role) VALUES (?, ?, ?, ?)').run(
      PROVIDER,
      PRACTICE,
      'Dr. Maya Patel',
      'dentist',
    );
    db.prepare('INSERT INTO provider_office (provider_id, office_id, effective_from) VALUES (?, ?, ?)').run(
      PROVIDER,
      OFFICE,
      '2020-01-01',
    );
    db.prepare(
      'INSERT INTO appointment_type (id, practice_id, name, color, provider_role, default_minutes) VALUES (?, ?, ?, ?, ?, ?)',
    ).run(VISIT_TYPE, PRACTICE, 'Restorative', '#e8eefc', 'dentist', 60);
    db.prepare('INSERT INTO person (id, first_name, last_name) VALUES (?, ?, ?)').run(
      CHAIR_PERSON,
      'Elena',
      'Marquez',
    );
    db.prepare('INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?, ?, ?, ?)').run(
      CHAIR_PATIENT,
      CHAIR_PERSON,
      PRACTICE,
      OFFICE,
    );
    db.prepare('INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?, ?, ?, ?)').run(
      CHAIR_CHART,
      CHAIR_PATIENT,
      'office',
      'elena-marquez',
    );
    db.prepare('INSERT INTO person (id, first_name, last_name) VALUES (?, ?, ?)').run(
      NOTE_PERSON,
      'Maximilian',
      'Bartholomew-Kensington',
    );
    db.prepare('INSERT INTO patient (id, person_id, practice_id, home_office_id) VALUES (?, ?, ?, ?)').run(
      NOTE_PATIENT,
      NOTE_PERSON,
      PRACTICE,
      OFFICE,
    );
    db.prepare('INSERT INTO chart (id, patient_id, role, document_folder) VALUES (?, ?, ?, ?)').run(
      NOTE_CHART,
      NOTE_PATIENT,
      'office',
      'maximilian-bartholomew-kensington',
    );
  } finally {
    db.close();
  }
}

let tempDir = '';
let server: TrackedServer | undefined;
let page: Browser | undefined;
let chairVisitId = '';
let noteVisitId = '';

before(async () => {
  tempDir = mkdtempSync(join(tmpdir(), 'prakari-note-lanes-'));
  const dbPath = join(tempDir, 'office.sqlite');
  const shareDir = join(tempDir, 'share');
  const logDir = join(tempDir, 'logs');
  mkdirSync(shareDir, { recursive: true });
  mkdirSync(logDir, { recursive: true });
  seedFixture(dbPath);
  const port = await freePort();
  const origin = originOf(port);
  server = startTrackedServer({
    worker: 0,
    name: 'note-lanes',
    port,
    file: import.meta.filename,
    command: serverBinary(repoRoot, process.env),
    args: ['--db', dbPath, '--test-clock', '--bind', `127.0.0.1:${port}`, '--share', shareDir],
    cwd: repoRoot,
    env: process.env,
    logDirectory: logDir,
  });
  await waitForUrl(server, `${origin}/`);
  page = new Browser('prakari-note-lanes', origin);

  await page.open('/');
  await page.getByLabel('Login').fill(TEST_LOGIN);
  await page.getByLabel('Password').fill(TEST_PASSWORD);
  await page.getByLabel('Password').press('Enter');
  await expect(page.getByTestId('operatory-header')).toHaveCount(4);
  await page.waitForPermissions();

  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date, 'missing book date');
  const bookingParams = JSON.stringify({
    bookDate: date,
    office: OFFICE,
    chairOp: OP_ONE,
    noteOp: NOTE_LANE_CALLS,
    provider: PROVIDER,
    visitType: VISIT_TYPE,
    chairPatient: CHAIR_PATIENT,
    notePatient: NOTE_PATIENT,
  });
  const bookedResponse = await page.evalScript(`(async () => {
    const { bookDate, office, chairOp, noteOp, provider, visitType, chairPatient, notePatient } = ${bookingParams};
    const book = async (key, patientId, operatoryId, time) => {
      const response = await fetch('/api/appointments', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({
          idempotency_key: key,
          patient_id: patientId,
          office_id: office,
          appointment_type_id: visitType,
          starts_local: bookDate + 'T' + time + ':00',
          minutes: 60,
          operatory_id: operatoryId,
          provider_id: provider,
          exam_dentist_id: null,
        }),
      });
      const body = await response.json();
      return { status: response.status, body };
    };
    return {
      chair: await book('note-lane-fixture-chair', chairPatient, chairOp, '09:00'),
      note: await book('note-lane-fixture-note', notePatient, noteOp, '10:00'),
    };
  })()`);
  const booked = bookedResponse.result as {
    chair: { status: number; body: { appointment_id: string } };
    note: { status: number; body: { appointment_id: string } };
  };
  assert.equal(booked.chair.status, 200, JSON.stringify(booked.chair));
  assert.equal(booked.note.status, 200, JSON.stringify(booked.note));
  chairVisitId = booked.chair.body.appointment_id;
  noteVisitId = booked.note.body.appointment_id;
});

beforeEach(async () => {
  assert.ok(page);
  await page.reset();
});

after(async () => {
  try {
    if (page) await page.close();
  } finally {
    if (server) await stopServers([server]);
    if (tempDir) rmSync(tempDir, { recursive: true, force: true });
  }
});

async function signIn(browser: Browser): Promise<void> {
  await browser.open('/');
  await browser.getByLabel('Login').fill(TEST_LOGIN);
  await browser.getByLabel('Password').fill(TEST_PASSWORD);
  await browser.getByLabel('Password').press('Enter');
  await expect(browser.getByTestId('operatory-header')).toHaveCount(4);
  await browser.waitForPermissions();
  await expect(browser.getByTestId('appointment-card')).toHaveCount(2);
}

type LayoutSnapshot = {
  headers: Array<{
    title: string;
    sub: string;
    fullText: string;
    kind: string | null;
    hasNoteLaneClass: boolean;
    hasDisc: boolean;
    discText: string;
    clinicianCount: number;
    left: number;
    right: number;
    width: number;
    background: string;
    titleColor: string;
    subColor: string;
  }>;
  columns: Array<{
    kind: string | null;
    hasNoteLaneClass: boolean;
    left: number;
    right: number;
    width: number;
    background: string;
  }>;
  tokens: {
    surface: string;
    doneFill: string;
    ground: string;
    ink: string;
    secondary: string;
    muted: string;
  };
  chairCard: {
    hasNoteLaneClass: boolean;
    noteLaneAttr: string | null;
    fontSize: number;
    paddingLeft: number;
    paddingRight: number;
    left: number;
    right: number;
    scrollWidth: number;
    clientWidth: number;
  };
  noteCard: {
    hasNoteLaneClass: boolean;
    noteLaneAttr: string | null;
    fontSize: number;
    paddingLeft: number;
    paddingRight: number;
    left: number;
    right: number;
    scrollWidth: number;
    clientWidth: number;
    nameWidth: number;
    nameRight: number;
    timeWidth: number;
    timeRight: number;
  };
};

async function measureLayout(browser: Browser): Promise<LayoutSnapshot> {
  const ids = JSON.stringify({ chairId: chairVisitId, noteId: noteVisitId });
  const response = await browser.evalScript(`(() => {
    const { chairId, noteId } = ${ids};
    const resolveToken = (property, token) => {
      const probe = document.createElement('span');
      probe.style[property] = 'var(' + token + ')';
      document.body.appendChild(probe);
      const resolved = getComputedStyle(probe)[property];
      probe.remove();
      return resolved;
    };
    const headers = [...document.querySelectorAll('[data-testid="operatory-header"]')].map((node) => {
      const rect = node.getBoundingClientRect();
      const title = node.querySelector('.title');
      const sub = node.querySelector('.sub');
      const disc = node.querySelector('.disc');
      return {
        title: (title?.textContent ?? '').trim(),
        sub: (sub?.textContent ?? '').trim(),
        fullText: (node.textContent ?? '').trim(),
        kind: node.getAttribute('data-operatory-kind'),
        hasNoteLaneClass: node.classList.contains('note-lane'),
        hasDisc: disc !== null,
        discText: (disc?.textContent ?? '').trim(),
        clinicianCount: node.querySelectorAll('[data-testid="chair-clinician"]').length,
        left: rect.left,
        right: rect.right,
        width: rect.width,
        background: getComputedStyle(node).backgroundColor,
        titleColor: title ? getComputedStyle(title).color : '',
        subColor: sub ? getComputedStyle(sub).color : '',
      };
    });
    const columns = [...document.querySelectorAll('[data-testid="operatory-column"]')].map((node) => {
      const rect = node.getBoundingClientRect();
      return {
        kind: node.getAttribute('data-operatory-kind'),
        hasNoteLaneClass: node.classList.contains('note-lane'),
        left: rect.left,
        right: rect.right,
        width: rect.width,
        background: getComputedStyle(node).backgroundColor,
      };
    });
    const chairNode = document.querySelector('[data-testid="appointment-card"][data-appointment-id="' + chairId + '"]');
    const noteNode = document.querySelector('[data-testid="appointment-card"][data-appointment-id="' + noteId + '"]');
    if (!chairNode || !noteNode) throw new Error('expected both appointment cards');
    const chairRect = chairNode.getBoundingClientRect();
    const chairStyle = getComputedStyle(chairNode);
    const noteRect = noteNode.getBoundingClientRect();
    const noteStyle = getComputedStyle(noteNode);
    const noteName = noteNode.querySelector('.name');
    const noteTime = noteNode.querySelector('.time');
    if (!noteName || !noteTime) throw new Error('expected name and time inside note card');
    const nameRect = noteName.getBoundingClientRect();
    const timeRect = noteTime.getBoundingClientRect();
    return {
      headers,
      columns,
      tokens: {
        surface: resolveToken('backgroundColor', '--surface'),
        doneFill: resolveToken('backgroundColor', '--done-fill'),
        ground: resolveToken('backgroundColor', '--ground'),
        ink: resolveToken('color', '--ink'),
        secondary: resolveToken('color', '--secondary'),
        muted: resolveToken('color', '--muted'),
      },
      chairCard: {
        hasNoteLaneClass: chairNode.classList.contains('note-lane-card'),
        noteLaneAttr: chairNode.getAttribute('data-note-lane'),
        fontSize: parseFloat(chairStyle.fontSize),
        paddingLeft: parseFloat(chairStyle.paddingLeft),
        paddingRight: parseFloat(chairStyle.paddingRight),
        left: chairRect.left,
        right: chairRect.right,
        scrollWidth: chairNode.scrollWidth,
        clientWidth: chairNode.clientWidth,
      },
      noteCard: {
        hasNoteLaneClass: noteNode.classList.contains('note-lane-card'),
        noteLaneAttr: noteNode.getAttribute('data-note-lane'),
        fontSize: parseFloat(noteStyle.fontSize),
        paddingLeft: parseFloat(noteStyle.paddingLeft),
        paddingRight: parseFloat(noteStyle.paddingRight),
        left: noteRect.left,
        right: noteRect.right,
        scrollWidth: noteNode.scrollWidth,
        clientWidth: noteNode.clientWidth,
        nameWidth: nameRect.width,
        nameRight: nameRect.right,
        timeWidth: timeRect.width,
        timeRight: timeRect.right,
      },
    };
  })()`);
  return response.result as LayoutSnapshot;
}

function assertGeometryAndCompactCard(snapshot: LayoutSnapshot, label: string): void {
  const chairHeaders = snapshot.headers.slice(0, 2);
  const noteHeaders = snapshot.headers.slice(2);
  const chairCols = snapshot.columns.slice(0, 2);
  const noteCols = snapshot.columns.slice(2);
  const lastChairHeader = chairHeaders[chairHeaders.length - 1];
  const lastChairCol = chairCols[chairCols.length - 1];

  for (const [index, noteHeader] of noteHeaders.entries()) {
    const noteCol = noteCols[index];
    assert.ok(
      noteHeader.left >= lastChairHeader.right - 1,
      `${label}: note header ${noteHeader.title} left ${noteHeader.left} < last chair right ${lastChairHeader.right}`,
    );
    assert.ok(
      noteCol.left >= lastChairCol.right - 1,
      `${label}: note col ${index} left ${noteCol.left} < last chair right ${lastChairCol.right}`,
    );
    assert.ok(
      Math.abs(noteHeader.left - noteCol.left) <= 1 && Math.abs(noteHeader.width - noteCol.width) <= 1,
      `${label}: header/column mismatch ${JSON.stringify({ noteHeader, noteCol })}`,
    );
    for (const chairCol of chairCols) {
      assert.ok(
        noteCol.width < chairCol.width,
        `${label}: note width ${noteCol.width} not narrower than chair width ${chairCol.width}`,
      );
      const ratio = noteCol.width / chairCol.width;
      assert.ok(
        Math.abs(ratio - 0.6) < 0.03,
        `${label}: note/chair width ratio ${ratio.toFixed(4)} outside 0.60 ± 0.03 (${noteCol.width} / ${chairCol.width})`,
      );
    }
  }

  const callsCol = noteCols[0];
  assert.equal(snapshot.chairCard.hasNoteLaneClass, false);
  assert.equal(snapshot.chairCard.noteLaneAttr, null);
  assert.equal(snapshot.noteCard.hasNoteLaneClass, true);
  assert.equal(snapshot.noteCard.noteLaneAttr, 'true');
  assert.ok(
    snapshot.noteCard.fontSize < snapshot.chairCard.fontSize,
    `${label}: note card font ${snapshot.noteCard.fontSize} not smaller than chair card ${snapshot.chairCard.fontSize}`,
  );
  assert.equal(snapshot.noteCard.fontSize, 11);
  assert.ok(
    snapshot.noteCard.paddingRight < snapshot.chairCard.paddingRight,
    `${label}: note card paddingRight ${snapshot.noteCard.paddingRight} not tighter than chair ${snapshot.chairCard.paddingRight}`,
  );
  assert.ok(
    snapshot.noteCard.left >= callsCol.left - 0.5 && snapshot.noteCard.right <= callsCol.right + 0.5,
    `${label}: note card [${snapshot.noteCard.left}, ${snapshot.noteCard.right}] exceeds Calls column [${callsCol.left}, ${callsCol.right}]`,
  );
  assert.ok(
    snapshot.noteCard.scrollWidth <= snapshot.noteCard.clientWidth,
    `${label}: note card overflow scrollWidth=${snapshot.noteCard.scrollWidth} clientWidth=${snapshot.noteCard.clientWidth}`,
  );
  assert.ok(snapshot.noteCard.nameWidth > 0 && snapshot.noteCard.nameRight <= snapshot.noteCard.right + 0.5);
  assert.ok(snapshot.noteCard.timeWidth > 0 && snapshot.noteCard.timeRight <= snapshot.noteCard.right + 0.5);
}

it('note lanes render after chairs at 60% width with muted Notes headers, compact cards, and no effect on chair utilization', async () => {
  assert.ok(page);
  await guard(page, 'note lanes render after chairs at 60% width with muted Notes headers', async () => {
    await page.setViewport(1280, 800);
    await signIn(page);

    const date = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(date);
    const dayBookResponse = await page.evalScript(`(async () => {
      const response = await fetch(${JSON.stringify(`/api/day-book?office_id=${encodeURIComponent(OFFICE)}&date=${date}`)});
      return await response.json();
    })()`);
    const book = dayBookResponse.result as DayBookPayload;
    assert.deepEqual(
      book.operatories.map((entry) => [entry.name, entry.kind]),
      [
        ['Calls', 'note_lane'],
        ['Op 1', 'chair'],
        ['Op 2', 'chair'],
        ['Reminders', 'note_lane'],
      ],
    );
    assert.equal(book.utilization.available_minutes, 1080);
    assert.equal(book.utilization.booked_minutes, 60);
    assert.equal(book.utilization.open_minutes, 1020);
    await expect(page.getByTestId('utilization')).toHaveText('6%');
    await expect(page.getByTestId('open-chair-time')).toHaveText('17h 00m');

    const desktop = await measureLayout(page);
    assert.deepEqual(
      desktop.headers.map((header) => header.title),
      ['Op 1', 'Op 2', 'Calls', 'Reminders'],
    );
    assert.deepEqual(
      desktop.headers.map((header) => header.kind),
      ['chair', 'chair', 'note_lane', 'note_lane'],
    );
    assert.deepEqual(
      desktop.columns.map((column) => column.kind),
      ['chair', 'chair', 'note_lane', 'note_lane'],
    );
    assert.deepEqual(
      desktop.headers.map((header) => header.hasNoteLaneClass),
      [false, false, true, true],
    );
    assert.deepEqual(
      desktop.columns.map((column) => column.hasNoteLaneClass),
      [false, false, true, true],
    );
    assert.deepEqual(
      desktop.headers.map((header) => header.sub),
      ['1.0h booked', '0.0h booked', 'Notes', 'Notes'],
    );
    assert.deepEqual(
      desktop.headers.map((header) => [header.hasDisc, header.discText]),
      [
        [true, '01'],
        [true, '02'],
        [false, ''],
        [false, ''],
      ],
    );
    for (const noteHeader of desktop.headers.slice(2)) {
      assert.equal(noteHeader.fullText.toLowerCase().includes('booked'), false, noteHeader.fullText);
      assert.equal(noteHeader.clinicianCount, 0);
      assert.equal(noteHeader.background, desktop.tokens.doneFill);
      assert.equal(noteHeader.titleColor, desktop.tokens.secondary);
      assert.equal(noteHeader.subColor, desktop.tokens.muted);
    }
    for (const chairHeader of desktop.headers.slice(0, 2)) {
      assert.equal(chairHeader.titleColor, desktop.tokens.ink);
    }
    for (const noteCol of desktop.columns.slice(2)) {
      assert.equal(noteCol.background, desktop.tokens.ground);
    }

    assertGeometryAndCompactCard(desktop, 'desktop 1280x800');

    const callsCol = page.locator('[data-testid="operatory-column"][data-operatory-kind="note_lane"]').first();
    const callsBox = await callsCol.boundingBox();
    await page.mouseMove(callsBox.x + callsBox.width / 2, callsBox.y + 420);
    await page.mouseDown();
    await page.mouseUp();
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    const chairTwoCol = page.locator('[data-testid="operatory-column"][data-operatory-kind="chair"]').nth(1);
    const chairTwoBox = await chairTwoCol.boundingBox();
    await page.mouseMove(chairTwoBox.x + chairTwoBox.width / 2, chairTwoBox.y + 420);
    await page.mouseDown();
    await page.mouseUp();
    await expect(page.getByTestId('gap-fill-menu')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('gap-fill-menu')).toHaveCount(0);

    await page.setViewport(800, 800);
    const narrow = await measureLayout(page);
    assertGeometryAndCompactCard(narrow, 'narrow 800x800');
  });
});
