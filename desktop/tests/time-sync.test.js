const assert = require('node:assert/strict');
const http = require('node:http');
const { after, before, describe, test } = require('node:test');
const {
  TIME_SYNC_OFF_WARNING,
  checkTimeSync,
  parseLinuxTimeSync,
  parseMacTimeSync,
  parseWindowsTimeSync,
} = require('../src/time-sync');
const {
  NORMAL_ICON_DATA_URL,
  TIME_SYNC_OFF_LABEL,
  TIME_SYNC_ON_LABEL,
  TIME_SYNC_UNKNOWN_LABEL,
  TRAY_TITLE,
  WARNING_ICON_DATA_URL,
} = require('../src/tray');
const { launchShell, poll } = require('./shell-harness');

function listen(handler) {
  return new Promise((resolve) => {
    const instance = http.createServer(handler);
    instance.listen(0, '127.0.0.1', () => resolve(instance));
  });
}

function serveAppPage(_request, response) {
  response.writeHead(200, { 'Content-Type': 'text/html' });
  response.end('<!doctype html><title>Prakari Server Ready</title><main id="status">ready</main>');
}

describe('OS time-sync parsers', () => {
  test('parseWindowsTimeSync classifies w32tm sources and sc query states', () => {
    const synced = parseWindowsTimeSync(
      'Leap Indicator: 0(no warning)\r\nSource: time.windows.com,0x9\r\nPoll Interval: 10 (1024s)\r\n',
    );
    assert.deepEqual(synced, {
      synced: true,
      source: 'w32tm',
      detail: 'time.windows.com,0x9',
      warning: null,
    });

    const localCmos = parseWindowsTimeSync('Stratum: 1\r\nSource: Local CMOS Clock\r\n');
    assert.deepEqual(localCmos, {
      synced: false,
      source: 'w32tm',
      detail: 'Local CMOS Clock',
      warning: TIME_SYNC_OFF_WARNING,
    });

    const freeRunning = parseWindowsTimeSync('Source: Free-running System Clock\n');
    assert.deepEqual(freeRunning, {
      synced: false,
      source: 'w32tm',
      detail: 'Free-running System Clock',
      warning: TIME_SYNC_OFF_WARNING,
    });

    const runningService = parseWindowsTimeSync(
      'SERVICE_NAME: w32time\r\n        TYPE               : 20  WIN32_SHARE_PROCESS\r\n        STATE              : 4  RUNNING\r\n',
    );
    assert.deepEqual(runningService, {
      synced: true,
      source: 'sc-query-w32time',
      detail: 'RUNNING',
      warning: null,
    });

    const stoppedService = parseWindowsTimeSync(
      'SERVICE_NAME: w32time\r\n        STATE              : 1  STOPPED\r\n',
    );
    assert.deepEqual(stoppedService, {
      synced: false,
      source: 'sc-query-w32time',
      detail: 'STOPPED',
      warning: TIME_SYNC_OFF_WARNING,
    });

    const unknown = parseWindowsTimeSync('The service has not been started. (0x80070426)\r\n');
    assert.deepEqual(unknown, {
      synced: null,
      source: 'windows',
      detail: 'indeterminate',
      warning: null,
    });
  });

  test('parseLinuxTimeSync classifies timedatectl show, status, and value outputs', () => {
    assert.deepEqual(parseLinuxTimeSync('NTP=yes\nNTPSynchronized=yes\n'), {
      synced: true,
      source: 'timedatectl-show',
      detail: 'NTPSynchronized=yes',
      warning: null,
    });

    assert.deepEqual(parseLinuxTimeSync('NTPSynchronized=no\n'), {
      synced: false,
      source: 'timedatectl-show',
      detail: 'NTPSynchronized=no',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(parseLinuxTimeSync('NTP=no\nNTPSynchronized=no\n'), {
      synced: false,
      source: 'timedatectl-show',
      detail: 'NTP=no',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(
      parseLinuxTimeSync(
        '               Local time: Wed 2026-11-25 10:00:00 MST\nSystem clock synchronized: yes\n              NTP service: active\n',
      ),
      {
        synced: true,
        source: 'timedatectl-status',
        detail: 'System clock synchronized: yes',
        warning: null,
      },
    );

    assert.deepEqual(
      parseLinuxTimeSync('System clock synchronized: no\n              NTP service: inactive\n'),
      {
        synced: false,
        source: 'timedatectl-status',
        detail: 'NTP service: inactive',
        warning: TIME_SYNC_OFF_WARNING,
      },
    );

    assert.deepEqual(parseLinuxTimeSync('yes\nyes\n'), {
      synced: true,
      source: 'timedatectl-value',
      detail: 'yes,yes',
      warning: null,
    });

    assert.deepEqual(parseLinuxTimeSync('no\nno\n'), {
      synced: false,
      source: 'timedatectl-value',
      detail: 'no,no',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(parseLinuxTimeSync(''), {
      synced: null,
      source: 'linux',
      detail: 'indeterminate',
      warning: null,
    });
  });

  test('parseMacTimeSync classifies launchctl, defaults, and systemsetup outputs without root errors', () => {
    assert.deepEqual(parseMacTimeSync('system/com.apple.timed = {\n\ttype = LaunchDaemon\n\tstate = running\n}\n'), {
      synced: true,
      source: 'launchctl-timed',
      detail: 'state = running',
      warning: null,
    });

    assert.deepEqual(parseMacTimeSync('system/com.apple.timed = {\n\tstate = not running\n}\n'), {
      synced: false,
      source: 'launchctl-timed',
      detail: 'state = not running',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(parseMacTimeSync('Network Time: On\n'), {
      synced: true,
      source: 'systemsetup',
      detail: 'Network Time: On',
      warning: null,
    });

    assert.deepEqual(parseMacTimeSync('Network Time: Off\n'), {
      synced: false,
      source: 'systemsetup',
      detail: 'Network Time: Off',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(parseMacTimeSync('0\n'), {
      synced: false,
      source: 'defaults-timed',
      detail: 'TMAutomaticTimeOnlyEnabled=0',
      warning: TIME_SYNC_OFF_WARNING,
    });

    assert.deepEqual(parseMacTimeSync('1\n'), {
      synced: true,
      source: 'defaults-timed',
      detail: 'TMAutomaticTimeOnlyEnabled=1',
      warning: null,
    });

    assert.deepEqual(parseMacTimeSync('You need administrator access to run this tool... exiting!\n'), {
      synced: null,
      source: 'darwin',
      detail: 'indeterminate',
      warning: null,
    });
  });
});

describe('checkTimeSync across platforms', () => {
  test('env override returns immediately without invoking OS commands', async () => {
    let called = 0;
    const execFile = async () => {
      called += 1;
      return { stdout: '' };
    };

    assert.deepEqual(
      await checkTimeSync({ platform: 'darwin', execFile, env: { PRAKARI_TIME_SYNC_OVERRIDE: 'on' } }),
      {
        synced: true,
        source: 'override',
        detail: 'PRAKARI_TIME_SYNC_OVERRIDE=on',
        warning: null,
      },
    );
    assert.deepEqual(
      await checkTimeSync({ platform: 'win32', execFile, env: { PRAKARI_TIME_SYNC_OVERRIDE: 'off' } }),
      {
        synced: false,
        source: 'override',
        detail: 'PRAKARI_TIME_SYNC_OVERRIDE=off',
        warning: TIME_SYNC_OFF_WARNING,
      },
    );
    assert.deepEqual(
      await checkTimeSync({ platform: 'linux', execFile, env: { PRAKARI_TIME_SYNC_OVERRIDE: 'unknown' } }),
      {
        synced: null,
        source: 'override',
        detail: 'PRAKARI_TIME_SYNC_OVERRIDE=unknown',
        warning: null,
      },
    );
    assert.equal(called, 0);
  });

  test('win32 queries w32tm first and falls back to sc query w32time on error', async () => {
    const calls = [];
    const stopped = await checkTimeSync({
      platform: 'win32',
      env: {},
      execFile: async (file, args) => {
        calls.push([file, ...args]);
        if (file === 'w32tm') {
          throw new Error('The service has not been started.');
        }
        return { stdout: 'SERVICE_NAME: w32time\r\n        STATE              : 1  STOPPED\r\n' };
      },
    });
    assert.deepEqual(calls, [
      ['w32tm', '/query', '/status'],
      ['sc', 'query', 'w32time'],
    ]);
    assert.deepEqual(stopped, {
      synced: false,
      source: 'sc-query-w32time',
      detail: 'STOPPED',
      warning: TIME_SYNC_OFF_WARNING,
    });

    const localClock = await checkTimeSync({
      platform: 'win32',
      env: {},
      execFile: async () => ({ stdout: 'Source: Local CMOS Clock\r\n' }),
    });
    assert.equal(localClock.synced, false);
    assert.equal(localClock.warning, TIME_SYNC_OFF_WARNING);

    const synced = await checkTimeSync({
      platform: 'win32',
      env: {},
      execFile: async () => ({ stdout: 'Source: pool.ntp.org\r\n' }),
    });
    assert.equal(synced.synced, true);
    assert.equal(synced.warning, null);

    const allFail = await checkTimeSync({
      platform: 'win32',
      env: {},
      execFile: async () => {
        throw new Error('ENOENT');
      },
    });
    assert.deepEqual(allFail, {
      synced: null,
      source: 'windows',
      detail: 'unavailable',
      warning: null,
    });
  });

  test('linux queries timedatectl show and falls back to timedatectl status and never throws', async () => {
    const off = await checkTimeSync({
      platform: 'linux',
      env: {},
      execFile: async (_file, args) => {
        if (args[0] === 'show') {
          return { stdout: 'NTP=no\nNTPSynchronized=no\n' };
        }
        throw new Error('unexpected fallback');
      },
    });
    assert.equal(off.synced, false);
    assert.equal(off.warning, TIME_SYNC_OFF_WARNING);

    const fallbackSynced = await checkTimeSync({
      platform: 'linux',
      env: {},
      execFile: async (_file, args) => {
        if (args[0] === 'show') {
          throw new Error('old systemd');
        }
        return { stdout: 'System clock synchronized: yes\nNTP service: active\n' };
      },
    });
    assert.equal(fallbackSynced.synced, true);
    assert.equal(fallbackSynced.warning, null);

    const missingTool = await checkTimeSync({
      platform: 'linux',
      env: {},
      execFile: async () => {
        throw new Error('ENOENT');
      },
    });
    assert.deepEqual(missingTool, {
      synced: null,
      source: 'linux',
      detail: 'unavailable',
      warning: null,
    });
  });

  test('darwin checks local OS state without root and never throws on failures', async () => {
    const calls = [];
    const launchctlRunning = await checkTimeSync({
      platform: 'darwin',
      env: {},
      execFile: async (file, args) => {
        calls.push([file, ...args]);
        if (file === 'defaults') {
          throw new Error('Domain not found');
        }
        if (file === 'launchctl') {
          return { stdout: 'system/com.apple.timed = {\n\tstate = running\n}\n' };
        }
        throw new Error('unexpected third call');
      },
    });
    assert.deepEqual(calls, [
      ['defaults', 'read', '/Library/Preferences/com.apple.timed', 'TMAutomaticTimeOnlyEnabled'],
      ['launchctl', 'print', 'system/com.apple.timed'],
    ]);
    assert.equal(launchctlRunning.synced, true);
    assert.equal(launchctlRunning.warning, null);

    const systemsetupOff = await checkTimeSync({
      platform: 'darwin',
      env: {},
      execFile: async (file) => {
        if (file === 'systemsetup') {
          return { stdout: 'Network Time: Off\n' };
        }
        throw new Error('unavailable');
      },
    });
    assert.equal(systemsetupOff.synced, false);
    assert.equal(systemsetupOff.warning, TIME_SYNC_OFF_WARNING);

    const nonRootError = await checkTimeSync({
      platform: 'darwin',
      env: {},
      execFile: async (file) => {
        if (file === 'systemsetup') {
          return { stdout: 'You need administrator access to run this tool... exiting!\n' };
        }
        throw new Error('unavailable');
      },
    });
    assert.deepEqual(nonRootError, {
      synced: null,
      source: 'darwin',
      detail: 'unavailable',
      warning: null,
    });

    const syncThrow = await checkTimeSync({
      platform: 'darwin',
      env: {},
      execFile: () => {
        throw new Error('boom');
      },
    });
    assert.equal(syncThrow.synced, null);
    assert.equal(syncThrow.warning, null);
  });

  test('unsupported platform returns indeterminate without throwing', async () => {
    const res = await checkTimeSync({ platform: 'freebsd', env: {} });
    assert.deepEqual(res, {
      synced: null,
      source: 'freebsd',
      detail: 'unsupported platform',
      warning: null,
    });
  });
});

describe('live Electron server tray time-sync warning', () => {
  let server;
  let serverUrl;

  before(async () => {
    server = await listen(serveAppPage);
    serverUrl = `http://127.0.0.1:${server.address().port}`;
  });

  after(async () => {
    await new Promise((resolve) => (server ? server.close(resolve) : resolve()));
  });

  test('warns in the live Electron tray when time sync is off while still loading the server URL', async () => {
    const shell = await launchShell(serverUrl, {
      env: { PRAKARI_TIME_SYNC_OVERRIDE: 'off' },
    });
    try {
      assert.equal(await shell.pageValue('location.origin'), serverUrl);
      assert.equal(await shell.pageValue('document.title'), 'Prakari Server Ready');
      assert.equal(await shell.pageValue('document.querySelector("#status").textContent'), 'ready');

      const state = await poll(
        () => shell.mainValue('globalThis.__prakariTray.getTrayState()'),
        (value) => value?.checked === true,
        'the time-sync check in Electron main',
      );
      assert.deepEqual(state, {
        checked: true,
        tooltip: `${TRAY_TITLE} — ${TIME_SYNC_OFF_WARNING}`,
        iconVariant: 'warning',
        menuLabels: ['Open Prakari', TIME_SYNC_OFF_LABEL, 'Quit Prakari'],
        timeSync: {
          synced: false,
          source: 'override',
          detail: 'PRAKARI_TIME_SYNC_OVERRIDE=off',
          warning: TIME_SYNC_OFF_WARNING,
        },
        serverWarnings: [],
        warnings: [TIME_SYNC_OFF_WARNING],
        destroyed: false,
      });

      const fromApp = await shell.mainValue('process.mainModule.require("electron").app.prakariTrayState()');
      assert.deepEqual(fromApp, state);

      const icons = await shell.mainValue(`(() => {
        const { nativeImage } = process.mainModule.require('electron');
        const normal = nativeImage.createFromDataURL(${JSON.stringify(NORMAL_ICON_DATA_URL)});
        const warning = nativeImage.createFromDataURL(${JSON.stringify(WARNING_ICON_DATA_URL)});
        return {
          normalEmpty: normal.isEmpty(),
          warningEmpty: warning.isEmpty(),
          normalSize: normal.getSize(),
          warningSize: warning.getSize(),
        };
      })()`);
      assert.deepEqual(icons, {
        normalEmpty: false,
        warningEmpty: false,
        normalSize: { width: 16, height: 16 },
        warningSize: { width: 16, height: 16 },
      });

      const withServerWarnings = await shell.mainValue(`(() => {
        globalThis.__prakariTray.setServerWarnings(['Clock skew detected on server', 'TLS certificate expires in 5 days']);
        return globalThis.__prakariTray.getTrayState();
      })()`);
      assert.equal(withServerWarnings.iconVariant, 'warning');
      assert.deepEqual(withServerWarnings.menuLabels, [
        'Open Prakari',
        TIME_SYNC_OFF_LABEL,
        'Warning: Clock skew detected on server',
        'Warning: TLS certificate expires in 5 days',
        'Quit Prakari',
      ]);
      assert.equal(
        withServerWarnings.tooltip,
        `${TRAY_TITLE} — ${TIME_SYNC_OFF_WARNING}; Clock skew detected on server; TLS certificate expires in 5 days`,
      );

      const adapter = await shell.pageValue(
        'JSON.stringify({ keys: Object.keys(window.prakari), frozen: Object.isFrozen(window.prakari), node: typeof window.require })',
      );
      assert.deepEqual(JSON.parse(adapter), { keys: [], frozen: true, node: 'undefined' });
    } finally {
      await shell.stop();
    }
  });

  test('shows Time sync: On with zero warnings when time sync is on', async () => {
    const shell = await launchShell(serverUrl, {
      env: { PRAKARI_TIME_SYNC_OVERRIDE: 'on' },
    });
    try {
      assert.equal(await shell.pageValue('location.origin'), serverUrl);

      const state = await poll(
        () => shell.mainValue('globalThis.__prakariTray.getTrayState()'),
        (value) => value?.checked === true,
        'the time-sync check in Electron main',
      );
      assert.deepEqual(state, {
        checked: true,
        tooltip: TRAY_TITLE,
        iconVariant: 'normal',
        menuLabels: ['Open Prakari', TIME_SYNC_ON_LABEL, 'Quit Prakari'],
        timeSync: {
          synced: true,
          source: 'override',
          detail: 'PRAKARI_TIME_SYNC_OVERRIDE=on',
          warning: null,
        },
        serverWarnings: [],
        warnings: [],
        destroyed: false,
      });

      const warned = await shell.mainValue(`(() => {
        globalThis.__prakariTray.setServerWarnings(['TLS certificate expires in 3 days']);
        return globalThis.__prakariTray.getTrayState();
      })()`);
      assert.equal(warned.iconVariant, 'warning');
      assert.deepEqual(warned.menuLabels, [
        'Open Prakari',
        TIME_SYNC_ON_LABEL,
        'Warning: TLS certificate expires in 3 days',
        'Quit Prakari',
      ]);
      assert.equal(warned.tooltip, `${TRAY_TITLE} — TLS certificate expires in 3 days`);

      const cleared = await shell.mainValue(`(() => {
        globalThis.__prakariTray.setServerWarnings([]);
        return globalThis.__prakariTray.getTrayState();
      })()`);
      assert.equal(cleared.iconVariant, 'normal');
      assert.equal(cleared.tooltip, TRAY_TITLE);
      assert.deepEqual(cleared.menuLabels, ['Open Prakari', TIME_SYNC_ON_LABEL, 'Quit Prakari']);
    } finally {
      await shell.stop();
    }
  });

  test('shows Time sync: Unknown with zero warnings when time sync is indeterminate', async () => {
    const shell = await launchShell(serverUrl, {
      env: { PRAKARI_TIME_SYNC_OVERRIDE: 'unknown' },
    });
    try {
      assert.equal(await shell.pageValue('location.origin'), serverUrl);

      const state = await poll(
        () => shell.mainValue('globalThis.__prakariTray.getTrayState()'),
        (value) => value?.checked === true,
        'the time-sync check in Electron main',
      );
      assert.deepEqual(state, {
        checked: true,
        tooltip: TRAY_TITLE,
        iconVariant: 'normal',
        menuLabels: ['Open Prakari', TIME_SYNC_UNKNOWN_LABEL, 'Quit Prakari'],
        timeSync: {
          synced: null,
          source: 'override',
          detail: 'PRAKARI_TIME_SYNC_OVERRIDE=unknown',
          warning: null,
        },
        serverWarnings: [],
        warnings: [],
        destroyed: false,
      });
    } finally {
      await shell.stop();
    }
  });
});
