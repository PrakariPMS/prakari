import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir, userInfo } from 'node:os';
import { join } from 'node:path';
import { it } from 'node:test';

import { withHome } from './fake-home.ts';
import { closeSessions, namesToClose, otherStartName, removeSessionFile, sessionFile } from './sessions.ts';

it('the other start name of a session adds the retry mark and the other name of a retry removes it', () => {
  assert.equal(otherStartName('prakari-chart-18406-77'), 'prakari-chart-18406-77-retry');
  assert.equal(otherStartName('prakari-chart-18406-77-retry'), 'prakari-chart-18406-77');
});

it('a run closes a session and its retry session', () => {
  assert.deepEqual(namesToClose('prakari-chart-18406-77'), ['prakari-chart-18406-77', 'prakari-chart-18406-77-retry']);
});

function seedFiles(directory: string, names: string[]): void {
  for (const name of names) writeFileSync(join(directory, name), '{}');
}

function refusesHome(home: string): void {
  const previous = process.env.HOME;
  process.env.HOME = home;
  try {
    assert.throws(() => sessionFile('pk483-unit'), /resolved the real home directory/);
    assert.throws(() => removeSessionFile('pk483-unit'), /resolved the real home directory/);
  } finally {
    if (previous === undefined) delete process.env.HOME;
    else process.env.HOME = previous;
  }
}

it('a unit test that resolves the real home directory is refused before it can touch a file', () => {
  refusesHome(userInfo().homedir);
});

it('a real home written with a trailing slash is refused', () => {
  refusesHome(`${userInfo().homedir}/`);
});

it('a symlink to the real home is refused', () => {
  const directory = mkdtempSync(join(tmpdir(), 'pk483-link-'));
  try {
    const link = join(directory, 'home-link');
    symlinkSync(userInfo().homedir, link);
    refusesHome(link);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

it('a unit test under a fake home resolves session files inside it', () =>
  withHome(async (directory) => {
    assert.equal(sessionFile('pk465-unit'), join(directory, 'pk465-unit.target'));
  }));

it('closing sessions closes each opened session and its retry session, then removes only their files', () =>
  withHome(async (directory) => {
    seedFiles(directory, ['a-1.target', 'a-1-retry.target', 'b-2.target', 'b-2-retry.target', 'a-1.sock', 'someone-else.target']);
    const opened = new Set(['a-1', 'b-2']);
    const closed: string[] = [];
    await closeSessions(opened, async (session) => {
      closed.push(`${session}:${existsSync(sessionFile(session))}`);
    });
    assert.deepEqual(closed, ['a-1:true', 'a-1-retry:true', 'b-2:true', 'b-2-retry:true']);
    assert.deepEqual(readdirSync(directory).sort(), ['a-1.sock', 'someone-else.target']);
    assert.equal(opened.size, 0);
  }));

it('closing a session whose close command leaves its file behind removes the file', () =>
  withHome(async (directory) => {
    seedFiles(directory, ['a-1.target']);
    await closeSessions(new Set(['a-1']), async () => undefined);
    assert.deepEqual(readdirSync(directory), []);
  }));
