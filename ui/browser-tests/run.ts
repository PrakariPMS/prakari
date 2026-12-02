import { spawn, type ChildProcess } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { TEST_LOGIN, TEST_PASSWORD } from './credentials.ts';
import { CdpBrowserHost, findBrowserBinary } from './cdp.ts';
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
import { announceWait, browserTestEnv } from './deadline.ts';
import { pinnedEnv } from './environment.ts';
import { portFree, resolvePorts, type PortAllocation, type PortPair } from './ports.ts';
import { acquireSlot, currentBranch, gitCommonDirectory, slotCount } from './slots.ts';
import { watchServerExit } from './server-exit.ts';
import { interrupt, stopServers } from './shutdown.ts';
import {
  failureKeepWarning,
  failureOutputLine,
  retainFailure,
  type FailureKeep,
  type FailureLogPaths,
} from './failures.ts';
import {
  buildWeighting,
  chooseFiles,
  durationsPath,
  exitCode,
  fileSize,
  formatSummary,
  parseDurations,
  recordDurations,
  sessionName,
  shardCount,
  splitShards,
  type DurationRecord,
  type FileResult,
} from './shards.ts';

let allocation: PortAllocation | undefined;
let releaseSlot: () => void = () => {};
let allocating: Promise<PortAllocation> | undefined;
let commonDirectory: string | null = null;
const openedSessions = new Set<string>();
const DATABASE_DIRECTORY = BROWSER_TARGET;

const uiDir = join(import.meta.dirname, '..');
const repoRoot = join(uiDir, '..');

type Server = TrackedServer;

const servers: Server[] = [];
const browserHosts: CdpBrowserHost[] = [];
let stopping = false;

function usingCdp(): boolean {
  return process.env.PRAKARI_BROWSER_TRANSPORT !== 'agent-browser' && findBrowserBinary() !== null;
}

function logDirectory(): string {
  const directory =
    process.env.PRAKARI_TEST_LOG_DIR ?? join(uiDir, 'test-results', 'browser-servers');
  mkdirSync(directory, { recursive: true });
  return directory;
}

function runCaptured(
  command: string,
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
  outputPath: string,
  track: (child: ChildProcess) => void,
): Promise<number> {
  return new Promise((resolveCode, reject) => {
    const child = spawn(command, args, { cwd, env: pinnedEnv(env), detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
    child.on('error', reject);
    track(child);
    const chunks: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => chunks.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => chunks.push(chunk));
    child.on('exit', (code) => {
      const output = Buffer.concat(chunks);
      writeFileSync(outputPath, output);
      process.stdout.write(output);
      resolveCode(code ?? 1);
    });
  });
}

function startServer(
  owner: Server[],
  worker: number,
  name: string,
  port: number,
  file: string,
  command: string,
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
): Server {
  const server = startTrackedServer({
    worker,
    name,
    port,
    file,
    command,
    args,
    cwd,
    env,
    logDirectory: logDirectory(),
  });
  servers.push(server);
  owner.push(server);
  return server;
}

function trackTestChild(
  owner: Server[],
  pair: PortPair,
  file: string,
  logPath: string,
  child: ChildProcess,
): void {
  if (child.pid === undefined) throw new Error(`failed to start tests for ${file}`);
  const tests: Server = {
    name: 'tests', pid: child.pid, port: pair.demo, file, logPath, exited: false, expectedExit: true, child,
  };
  watchServerExit(child, tests);
  servers.push(tests);
  owner.push(tests);
}

function closeSession(session: string): Promise<void> {
  if (usingCdp()) return Promise.resolve();
  const child = spawn('agent-browser', ['--session', session, 'close'], {
    env: pinnedEnv(process.env),
    stdio: 'ignore',
  });
  return new Promise<void>((resolve) => {
    child.on('error', () => resolve());
    child.on('exit', () => resolve());
  });
}

async function closeAllBrowserHosts(): Promise<void> {
  const hosts = browserHosts.splice(0, browserHosts.length);
  await Promise.all(hosts.map((host) => host.close().catch(() => undefined)));
}

async function shutdown(code: number): Promise<void> {
  if (stopping) return;
  stopping = true;
  try {
    if (allocating) allocation = await allocating;
    await closeAllBrowserHosts();
    await interrupt(servers, openedSessions, closeSession);
  } finally {
    await allocation?.release();
    releaseSlot();
    process.exit(code);
  }
}

process.on('SIGINT', () => {
  void shutdown(130);
});
process.on('SIGTERM', () => {
  void shutdown(143);
});

function tryGitCommonDirectory(cwd: string): string | null {
  try {
    return gitCommonDirectory(cwd);
  } catch {
    return null;
  }
}

function readDurations(path: string | null): DurationRecord {
  if (path === null) return {};
  try {
    return parseDurations(readFileSync(path, 'utf8'));
  } catch {
    return {};
  }
}

async function main(): Promise<number> {
  announceWait(process.env, (line) => console.error(line));
  const slots = slotCount(process.env);
  commonDirectory = slots > 0 ? gitCommonDirectory(repoRoot) : tryGitCommonDirectory(repoRoot);
  if (slots > 0 && commonDirectory !== null) {
    releaseSlot = await acquireSlot({ directory: commonDirectory, slots, branch: currentBranch(repoRoot) });
  }
  const started = Date.now();
  const recordPath = commonDirectory ? durationsPath(commonDirectory) : null;
  const rawArgs = process.argv.slice(2);
  const skipBuild = rawArgs.includes('--no-build');
  const fileArgs = rawArgs.filter((arg) => arg !== '--no-build');
  const files = chooseFiles(fileArgs, import.meta.dirname);
  const weighting = buildWeighting(files, readDurations(recordPath), fileSize);
  const shards = splitShards(files, shardCount(process.env), weighting.weight);
  allocating = resolvePorts(process.env, shards.length);
  allocation = await allocating;
  if (stopping) return 1;
  const pairs = allocation.pairs;
  if (pairs.length < shards.length) {
    console.error(`explicit ports pin one worker: running ${files.length} files serially instead of ${shards.length} shards`);
    shards.splice(0, shards.length, files);
  }
  console.error(weighting.summary);
  for (const [index, pair] of pairs.entries()) {
    console.error(`worker ${index}: demo ${pair.demo}, database ${pair.database}, ${shards[index].length} files`);
  }
  const busy: number[] = [];
  for (const port of pairs.flatMap((pair) => [pair.demo, pair.database])) {
    if (!(await portFree(port))) busy.push(port);
  }
  if (busy.length > 0) {
    for (const port of busy) console.error(`port ${port} is already in use`);
    return 1;
  }

  const buildEnv = skipBuild ? { ...process.env, PRAKARI_SKIP_BUILD: '1' } : process.env;
  const built = await prepareDemoOffice(repoRoot, uiDir, buildEnv);
  if (built !== 0) return built;

  const results = (await Promise.all(shards.map((shard, index) => runShard(index, pairs[index], shard)))).flat();
  if (!stopping && recordPath !== null) {
    const warning = recordDurations(recordPath, results);
    if (warning !== null) console.error(warning);
  }
  console.error(formatSummary(results, Date.now() - started));
  return exitCode(results);
}

type FileRun = { code: number; keptDirectory: string | null; logs: FailureLogPaths; tail: string };

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function keepFileEvidence(
  file: string,
  code: number | null,
  thrownError: string | null,
  runnerError: string | null,
  logs: FailureLogPaths,
): FailureKeep {
  let branch = 'unknown';
  if (commonDirectory !== null) {
    try {
      branch = currentBranch(repoRoot);
    } catch (error) {
      console.error(failureKeepWarning(file, error));
    }
  }
  const kept = retainFailure({
    code,
    thrownError,
    gitCommonDir: commonDirectory,
    branch,
    file,
    at: new Date(),
    logs,
    runnerError,
  });
  if (kept.warning !== null) console.error(kept.warning);
  if (kept.directory !== null) console.error(failureOutputLine(file, kept.directory));
  return kept;
}

async function resetDemoServer(port: number): Promise<boolean> {
  try {
    const response = await fetch(`${originOf(port)}/api/test/reset`, {
      method: 'POST',
      signal: AbortSignal.timeout(10_000),
    });
    return response.status === 204;
  } catch {
    return false;
  }
}

async function runShard(worker: number, pair: PortPair, shard: string[]): Promise<FileResult[]> {
  const results: FileResult[] = [];
  const demoShareDirectory = join(repoRoot, DATABASE_DIRECTORY, `share-demo-${pair.demo}`);
  const shardServers: Server[] = [];
  let demo: Server | undefined;
  let browserHost: CdpBrowserHost | null = null;

  const ensureDemo = async (file: string, needsReset: boolean): Promise<Server> => {
    rmSync(demoShareDirectory, { recursive: true, force: true });
    mkdirSync(demoShareDirectory, { recursive: true });
    if (demo && !demo.exited) {
      if (!needsReset) return demo;
      if (await resetDemoServer(pair.demo)) return demo;
      await stopServers([demo]).catch(() => undefined);
      demo = undefined;
    }
    demo = startServer(
      shardServers,
      worker,
      'demo',
      pair.demo,
      file,
      serverBinary(repoRoot, process.env),
      demoOfficeArgs(pair.demo, demoShareDirectory),
      repoRoot,
      process.env,
    );
    await waitForUrl(demo, `${originOf(pair.demo)}/`);
    return demo;
  };

  if (usingCdp() && shard.length > 0 && !stopping) {
    browserHost = await CdpBrowserHost.start(15_000, pinnedEnv(process.env));
    browserHosts.push(browserHost);
  }

  try {
    for (let index = 0; index < shard.length; index += 1) {
      const file = shard[index];
      if (stopping) break;
      const started = Date.now();
      const run = await runFile(worker, pair, file, demoShareDirectory, () => ensureDemo(file, index > 0), browserHost?.wsUrl ?? null).catch((error: unknown) => {
        const thrown = errorText(error);
        console.error(`${file} failed\n${thrown}`);
        const kept = keepFileEvidence(file, null, thrown, null, { tests: null, demo: null, database: null });
        return { code: 1, keptDirectory: kept.directory, logs: { tests: null, demo: null, database: null }, tail: kept.tail };
      });
      results.push({
        file,
        code: run.code,
        milliseconds: Date.now() - started,
        keptDirectory: run.keptDirectory,
        logs: run.logs,
        tail: run.tail,
      });
    }
  } finally {
    if (browserHost) {
      const idx = browserHosts.indexOf(browserHost);
      if (idx >= 0) browserHosts.splice(idx, 1);
      await browserHost.close().catch(() => undefined);
    }
    await stopServers(shardServers).catch(() => undefined);
  }
  return results;
}

async function runFile(
  worker: number,
  pair: PortPair,
  file: string,
  demoShareDirectory: string,
  ensureDemo: () => Promise<Server>,
  cdpBrowserUrl: string | null,
): Promise<FileRun> {
  const logs: FailureLogPaths = { tests: null, demo: null, database: null };
  let code: number | null = null;
  let runnerError: string | null = null;
  let stopError: string | null = null;
  const usesDatabase = readFileSync(file, 'utf8').includes('PRAKARI_DATABASE_URL');
  const own: Server[] = [];
  const shareDirectory = join(repoRoot, DATABASE_DIRECTORY, `share-${pair.database}`);
  let database: Server | undefined;
  try {
    const demoPromise = ensureDemo();
    if (usesDatabase) {
      database = startServer(
        own,
        worker,
        'database',
        pair.database,
        file,
        join(uiDir, 'browser-tests', 'serve-database.sh'),
        [String(pair.database), join(DATABASE_DIRECTORY, `office-${pair.database}.sqlite`), shareDirectory],
        uiDir,
        {
          ...process.env,
          PRAKARI_TEST_LOGIN: TEST_LOGIN,
          PRAKARI_TEST_PASSWORD: TEST_PASSWORD,
        },
      );
      logs.database = database.logPath;
    }
    const [demo] = await Promise.all([
      demoPromise,
      ...(database ? [waitForUrl(database, `${originOf(pair.database)}/`)] : []),
    ]);
    logs.demo = demo.logPath;
    if (!stopping) {
      const suffix = `-${pair.demo}-${process.pid}`;
      openedSessions.add(`${sessionName(file)}${suffix}`);
      const outputPath = join(logDirectory(), `prakari-output-${sessionName(file)}${suffix}.log`);
      logs.tests = outputPath;
      const extraEnv: Record<string, string> = {
        PRAKARI_DEMO_URL: originOf(pair.demo),
        PRAKARI_DATABASE_URL: originOf(pair.database),
        PRAKARI_SHARE_DIR: shareDirectory,
        PRAKARI_DEMO_SHARE_DIR: demoShareDirectory,
        PRAKARI_SESSION_SUFFIX: suffix,
      };
      if (cdpBrowserUrl !== null) extraEnv.PRAKARI_CDP_BROWSER_URL = cdpBrowserUrl;
      code = await runCaptured('node', ['--test', '--test-concurrency=1', file], uiDir, browserTestEnv(process.env, extraEnv), outputPath, (child) => trackTestChild(own, pair, file, outputPath, child));
    } else {
      code = 1;
    }
  } catch (error) {
    runnerError = errorText(error);
    console.error(`${file} failed\n${runnerError}`);
  } finally {
    try {
      await stopServers(own);
    } catch (error) {
      stopError = errorText(error);
      console.error(`${file} failed\n${stopError}`);
    }
  }
  const kept = keepFileEvidence(file, code, stopError, runnerError, logs);
  const reported = code === null || (code === 0 && (runnerError !== null || stopError !== null)) ? 1 : code;
  return { code: reported, keptDirectory: kept.directory, logs, tail: kept.tail };
}

try {
  const code = await main();
  process.exitCode = code;
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
} finally {
  if (!stopping) {
    stopping = true;
    try {
      await closeAllBrowserHosts();
      await interrupt(servers, openedSessions, closeSession);
    } finally {
      await allocation?.release();
    }
  }
  releaseSlot();
}
