export type ClockSnapshot = {
  mode: 'system' | 'travel' | 'freeze';
  server_now: string;
  offset_ms: number;
};

export type BrowserAdvanceResult = {
  now: number;
  fired: number;
};

export type BrowserInstallOptions = {
  freeze?: boolean;
  now?: number | string | Date;
};

export type TimecopTarget = {
  request(path: string, init?: RequestInit): Promise<Response>;
  evalScript(script: string): Promise<{ result?: unknown }>;
  isOnOrigin(): boolean;
};

function toIso(value: string | Date): string {
  return value instanceof Date ? value.toISOString() : value;
}

function toEpochMs(value: number | string | Date | undefined): number | undefined {
  if (value === undefined) return undefined;
  if (typeof value === 'number') return value;
  const parsed = value instanceof Date ? value.getTime() : Date.parse(value);
  if (!Number.isFinite(parsed)) throw new Error(`invalid timestamp: ${String(value)}`);
  return parsed;
}

export class Timecop {
  private readonly target: TimecopTarget;
  private serverDirty = false;
  private browserInstalled = false;

  constructor(target: TimecopTarget) {
    this.target = target;
  }

  async status(): Promise<ClockSnapshot> {
    const response = await this.target.request('/api/test/clock');
    if (!response.ok) throw new Error(`GET /api/test/clock returned ${response.status}`);
    return (await response.json()) as ClockSnapshot;
  }

  async installBrowser(options: BrowserInstallOptions = {}): Promise<void> {
    const payload: { freeze?: boolean; now?: number } = {};
    if (options.freeze !== undefined) payload.freeze = options.freeze;
    const now = toEpochMs(options.now);
    if (now !== undefined) payload.now = now;
    await this.target.evalScript(`globalThis.__abTimecop.install(${JSON.stringify(payload)})`);
    this.browserInstalled = true;
  }

  async advanceBrowser(ms: number): Promise<BrowserAdvanceResult> {
    const data = await this.target.evalScript(`globalThis.__abTimecop.advance(${JSON.stringify(ms)})`);
    this.browserInstalled = true;
    return data.result as BrowserAdvanceResult;
  }

  async restoreBrowser(): Promise<void> {
    if (!this.target.isOnOrigin()) {
      this.browserInstalled = false;
      return;
    }
    await this.target.evalScript(`(() => {
      try { sessionStorage.removeItem('__abClockOffsetMs'); } catch {}
      return globalThis.__abTimecop ? globalThis.__abTimecop.restore() : null;
    })()`);
    this.browserInstalled = false;
  }

  async freeze(at?: string | Date): Promise<ClockSnapshot> {
    const body = at === undefined ? { mode: 'freeze' } : { mode: 'freeze', at: toIso(at) };
    const snapshot = await this.postServerClock(body);
    this.serverDirty = true;
    await this.syncBrowserToSnapshot(snapshot, true);
    return snapshot;
  }

  async travel(at: string | Date): Promise<ClockSnapshot> {
    const snapshot = await this.postServerClock({ mode: 'travel', at: toIso(at) });
    this.serverDirty = true;
    await this.syncBrowserToSnapshot(snapshot, false);
    return snapshot;
  }

  async advance(ms: number): Promise<ClockSnapshot> {
    const snapshot = await this.postServerClock({ mode: 'advance', ms });
    this.serverDirty = true;
    if (this.target.isOnOrigin()) {
      await this.writeBrowserOffset(snapshot.offset_ms);
      if (this.browserInstalled) {
        await this.advanceBrowser(ms);
      } else {
        await this.installBrowser({ freeze: snapshot.mode === 'freeze', now: Date.parse(snapshot.server_now) });
      }
    }
    return snapshot;
  }

  async reset(): Promise<ClockSnapshot> {
    const snapshot = await this.postServerClock({ mode: 'reset' });
    this.serverDirty = false;
    await this.restoreBrowser();
    return snapshot;
  }

  async resetIfDirty(): Promise<void> {
    this.browserInstalled = false;
    if (!this.serverDirty) return;
    await this.postServerClock({ mode: 'reset' });
    this.serverDirty = false;
  }

  private async postServerClock(body: Record<string, unknown>): Promise<ClockSnapshot> {
    const response = await this.target.request('/api/test/clock', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!response.ok) {
      throw new Error(`POST /api/test/clock returned ${response.status}: ${await response.text()}`);
    }
    return (await response.json()) as ClockSnapshot;
  }

  private async writeBrowserOffset(offsetMs: number): Promise<void> {
    await this.target.evalScript(
      `(() => { try { sessionStorage.setItem('__abClockOffsetMs', ${JSON.stringify(String(offsetMs))}); } catch {} return true; })()`,
    );
  }

  private async syncBrowserToSnapshot(snapshot: ClockSnapshot, freeze: boolean): Promise<void> {
    if (!this.target.isOnOrigin()) return;
    await this.writeBrowserOffset(snapshot.offset_ms);
    await this.installBrowser({ freeze, now: Date.parse(snapshot.server_now) });
  }
}
