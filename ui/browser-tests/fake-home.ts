import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export function withHome(run: (directory: string) => Promise<void>): Promise<void> {
  const home = mkdtempSync(join(tmpdir(), 'pk453-home-'));
  const directory = join(home, '.agent-browser');
  mkdirSync(directory);
  const previous = process.env.HOME;
  process.env.HOME = home;
  const restore = (): void => {
    if (previous === undefined) delete process.env.HOME;
    else process.env.HOME = previous;
    rmSync(home, { recursive: true, force: true });
  };
  return run(directory).finally(restore);
}
