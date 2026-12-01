import { spawn } from 'node:child_process';
import { mkdirSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

import { Browser, expectLocator as expect } from './browser.ts';
import {
  BROWSER_TARGET,
  demoOfficeArgs,
  originOf,
  prepareDemoOffice,
  serverBinary,
  startTrackedServer,
  waitForUrl,
  type TrackedServer,
} from './demo-office.ts';
import { pinnedEnv } from './environment.ts';
import { resolvePorts, type PortAllocation } from './ports.ts';
import { DARK_COMMAND_BAR, SCENES, SNAPSHOT_WIDTHS, snapshotName, type Scene } from './scenes.ts';
import { pinOfficeClock } from './server-clock.ts';
import { acquireSlot, currentBranch, gitCommonDirectory, slotCount } from './slots.ts';
import { stopServers } from './shutdown.ts';

const uiDir = join(import.meta.dirname, '..');
const repoRoot = join(uiDir, '..');

class SchemeUnsupported extends Error {}

type Args = { outDir: string; scene: string | null };

function readArgs(argv: string[]): Args {
  let outDir = '';
  let scene: string | null = null;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index] ?? '';
    if (arg === '--out-dir') {
      outDir = argv[index + 1] ?? '';
      index += 1;
    } else if (arg === '--scene') {
      scene = argv[index + 1] ?? '';
      index += 1;
    } else if (arg.startsWith('--out-dir=')) {
      outDir = arg.slice('--out-dir='.length);
    } else if (arg.startsWith('--scene=')) {
      scene = arg.slice('--scene='.length);
    } else {
      throw new Error(`unknown argument ${arg}`);
    }
  }
  if (outDir === '') throw new Error('pass --out-dir <dir>');
  if (scene === '') throw new Error('pass --scene <name>');
  return { outDir, scene };
}

function driverMediaHelp(): Promise<string> {
  return new Promise((resolveHelp) => {
    const child = spawn('agent-browser', ['set', '--help'], { env: pinnedEnv(process.env) });
    const chunks: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => chunks.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => chunks.push(chunk));
    child.on('error', () => resolveHelp('agent-browser set --help failed to start'));
    child.on('exit', () => resolveHelp(Buffer.concat(chunks).toString()));
  });
}

async function setScheme(page: Browser, scheme: 'dark' | 'light'): Promise<void> {
  try {
    await page.run(['set', 'media', scheme]);
  } catch (error) {
    const help = await driverMediaHelp();
    throw new SchemeUnsupported(
      `the browser driver cannot emulate ${scheme}\n${error instanceof Error ? error.message : error}\n${help}`,
    );
  }
}

async function shoot(page: Browser, outDir: string, scene: string, width: number, dark: boolean): Promise<void> {
  const path = resolve(outDir, snapshotName(scene, width, dark));
  await page.run(['screenshot', path]);
  const size = statSync(path).size;
  if (size === 0) throw new Error(`empty screenshot ${path}`);
  console.log(path);
}

async function confirmDark(page: Browser, scene: Scene, width: number, height: number): Promise<void> {
  await setScheme(page, 'dark');
  await expect(page.getByTestId('command-bar')).toHaveCSS('background-color', DARK_COMMAND_BAR);
  if (scene.name !== 'command-bar-toast') return;
  const text = await page.evaluate(() => document.querySelector('[data-testid="chart-toast"]')?.textContent ?? '');
  if (text.includes('Recorded: Missing #28')) return;
  await scene.reach(page);
  await page.setViewport(width, height);
  await setScheme(page, 'dark');
  await expect(page.getByTestId('command-bar')).toHaveCSS('background-color', DARK_COMMAND_BAR);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #28');
}

async function assertSceneState(page: Browser, scene: Scene): Promise<void> {
  if (scene.user === null) return;
  const read = await page.request('/api/session', { headers: { cookie: `session=${await page.sessionCookie()}` } });
  const actual = ((await read.json()) as { user_id: string }).user_id;
  if (actual !== scene.user) throw new Error(`${scene.name} names user ${scene.user} but signed in as ${actual}`);
  await expect(page.getByTestId('clock-skew')).toHaveCount(0);
}

async function capture(page: Browser, scene: Scene, outDir: string): Promise<void> {
  for (const size of SNAPSHOT_WIDTHS) {
    await page.reset();
    await page.setViewport(size.width, size.height);
    if (scene.user !== null) await pinOfficeClock(page, await page.signInAs(scene.user));
    await scene.reach(page);
    await page.setViewport(size.width, size.height);
    await assertSceneState(page, scene);
    await shoot(page, outDir, scene.name, size.width, false);
    if (!scene.dark) continue;
    await confirmDark(page, scene, size.width, size.height);
    await shoot(page, outDir, scene.name, size.width, true);
    await setScheme(page, 'light');
  }
}

async function allocatePorts(): Promise<PortAllocation> {
  for (let attempt = 1; attempt <= 6; attempt += 1) {
    try {
      return await resolvePorts(process.env, 1);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (!message.includes('no room') || attempt === 6) throw error;
      console.error(`${message}; waiting to retry`);
      await delay(5_000);
    }
  }
  throw new Error('no browser port pair');
}

async function main(): Promise<number> {
  const args = readArgs(process.argv.slice(2));
  const chosen = args.scene === null ? SCENES : SCENES.filter((scene) => scene.name === args.scene);
  if (chosen.length === 0) {
    console.error(`unknown scene ${args.scene}`);
    return 1;
  }
  const outDir = resolve(args.outDir);
  mkdirSync(outDir, { recursive: true });
  const slots = slotCount(process.env);
  let releaseSlot: () => void = () => {};
  let allocation: PortAllocation | undefined;
  let demo: TrackedServer | undefined;
  let page: Browser | undefined;
  let code = 0;
  try {
    if (slots > 0) {
      releaseSlot = await acquireSlot({ directory: gitCommonDirectory(repoRoot), slots, branch: currentBranch(repoRoot) });
    }
    allocation = await allocatePorts();
    const pair = allocation.pairs[0];
    if (pair === undefined) {
      console.error('no browser port pair');
      return 1;
    }
    const prepared = await prepareDemoOffice(repoRoot, uiDir, process.env);
    if (prepared !== 0) return prepared;
    const shareDirectory = join(repoRoot, BROWSER_TARGET, `share-demo-${pair.demo}`);
    mkdirSync(shareDirectory, { recursive: true });
    const logDirectory = join(outDir, 'server-logs');
    mkdirSync(logDirectory, { recursive: true });
    demo = startTrackedServer({
      worker: 0,
      name: 'demo',
      port: pair.demo,
      file: 'snapshot',
      command: serverBinary(repoRoot, process.env),
      args: demoOfficeArgs(pair.demo, shareDirectory),
      cwd: repoRoot,
      env: process.env,
      logDirectory,
    });
    await waitForUrl(demo, `${originOf(pair.demo)}/`);
    page = new Browser(`prakari-snapshot-${process.pid}`, originOf(pair.demo));
    const failed: string[] = [];
    for (const scene of chosen) {
      try {
        await capture(page, scene, outDir);
      } catch (error) {
        if (error instanceof SchemeUnsupported) {
          console.error(error.message);
          return 1;
        }
        console.error(`${scene.name} failed\n${error instanceof Error ? error.message : error}`);
        failed.push(scene.name);
      }
    }
    if (failed.length > 0) {
      console.error(`failed: ${failed.join(', ')}`);
      code = 1;
    }
    return code;
  } finally {
    if (page) await page.close().catch(() => undefined);
    if (demo) await stopServers([demo]);
    try {
      if (allocation) await allocation.release();
    } finally {
      releaseSlot();
    }
  }
}

try {
  const code = await main();
  process.exitCode = code;
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
}
