import { readFileSync } from 'node:fs';
import type { ChildProcess } from 'node:child_process';

const TAIL_LINES = 20;

export type WatchedServer = {
  name: string;
  pid: number;
  port: number;
  logPath: string;
  file: string;
  expectedExit: boolean;
  exited: boolean;
};

export function logTail(path: string, lines = TAIL_LINES): string {
  try {
    return readFileSync(path, 'utf8').trimEnd().split('\n').slice(-lines).join('\n');
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

export function exitReport(server: WatchedServer, code: number | null, signal: NodeJS.Signals | null): string {
  const how = signal === null ? `exit code ${code}` : `signal ${signal}`;
  return [
    `${server.name} died while ${server.file} was running: pid ${server.pid}, port ${server.port}, ${how}`,
    `last lines of ${server.logPath}:`,
    logTail(server.logPath),
  ].join('\n');
}

export function watchServerExit(
  child: ChildProcess,
  server: WatchedServer,
  report: (text: string) => void = console.error,
): void {
  child.on('exit', (code, signal) => {
    server.exited = true;
    if (!server.expectedExit) report(exitReport(server, code, signal));
  });
}
