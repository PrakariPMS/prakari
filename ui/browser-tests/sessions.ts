import { realpathSync, rmSync } from 'node:fs';
import { homedir, userInfo } from 'node:os';
import { join, resolve } from 'node:path';

const SESSION_FILE_SUFFIX = '.target';
const RETRY_MARK = '-retry';

const UNIT_TEST_FILE_SUFFIX = '.unit.test.ts';

function realPath(path: string): string {
  try {
    return realpathSync(path);
  } catch {
    return resolve(path);
  }
}

function harnessHome(): string {
  const home = homedir();
  const underUnitTest = process.argv[1]?.endsWith(UNIT_TEST_FILE_SUFFIX) ?? false;
  if (underUnitTest && realPath(home) === realPath(userInfo().homedir)) {
    throw new Error(`a harness unit test resolved the real home directory ${home}; run it under withHome`);
  }
  return home;
}

export function sessionFile(session: string): string {
  return join(harnessHome(), '.agent-browser', `${session}${SESSION_FILE_SUFFIX}`);
}

export function removeSessionFile(session: string): void {
  rmSync(sessionFile(session), { force: true });
}

export async function closeSessions(
  opened: Set<string>,
  close: (session: string) => Promise<void>,
): Promise<void> {
  for (const name of [...opened]) {
    opened.delete(name);
    for (const session of namesToClose(name)) {
      await close(session);
      removeSessionFile(session);
    }
  }
}

export function otherStartName(session: string): string {
  return session.endsWith(RETRY_MARK) ? session.slice(0, -RETRY_MARK.length) : `${session}${RETRY_MARK}`;
}

export function namesToClose(session: string): string[] {
  return [session, otherStartName(session)];
}
