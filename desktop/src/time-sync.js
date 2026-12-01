const { execFile: nodeExecFile } = require('node:child_process');
const { promisify } = require('node:util');

const defaultExecFile = promisify(nodeExecFile);

const COMMAND_TIMEOUT_MS = 3000;
const TIME_SYNC_OFF_WARNING =
  'Time sync is off on this server PC. Turn on automatic network time so clinical timestamps stay accurate.';

function result(synced, source, detail) {
  return {
    synced,
    source,
    detail,
    warning: synced === false ? TIME_SYNC_OFF_WARNING : null,
  };
}

function parseOverride(env) {
  const raw = env?.PRAKARI_TIME_SYNC_OVERRIDE;
  if (typeof raw !== 'string') {
    return null;
  }
  const normalized = raw.trim().toLowerCase();
  if (normalized === 'on') {
    return result(true, 'override', 'PRAKARI_TIME_SYNC_OVERRIDE=on');
  }
  if (normalized === 'off') {
    return result(false, 'override', 'PRAKARI_TIME_SYNC_OVERRIDE=off');
  }
  if (normalized === 'unknown') {
    return result(null, 'override', 'PRAKARI_TIME_SYNC_OVERRIDE=unknown');
  }
  return null;
}

function parseWindowsTimeSync(output) {
  const text = typeof output === 'string' ? output : '';
  const sourceMatch = text.match(/^\s*Source\s*:\s*(.+)$/im);
  if (sourceMatch) {
    const sourceValue = sourceMatch[1].trim();
    if (/^(?:local cmos clock|free-running system clock)\b/i.test(sourceValue)) {
      return result(false, 'w32tm', sourceValue);
    }
    if (sourceValue.length > 0) {
      return result(true, 'w32tm', sourceValue);
    }
  }

  const stateMatch = text.match(/^\s*STATE\s*:\s*\d+\s+(RUNNING|STOPPED|STOP_PENDING|START_PENDING|PAUSED)\b/im);
  if (stateMatch) {
    const state = stateMatch[1].toUpperCase();
    if (state === 'RUNNING') {
      return result(true, 'sc-query-w32time', state);
    }
    if (state === 'STOPPED' || state === 'STOP_PENDING' || state === 'PAUSED') {
      return result(false, 'sc-query-w32time', state);
    }
    return result(null, 'sc-query-w32time', state);
  }

  return result(null, 'windows', 'indeterminate');
}

function parseLinuxTimeSync(output) {
  const text = typeof output === 'string' ? output : '';
  const syncedMatch = text.match(/^\s*NTPSynchronized\s*=\s*(yes|no|true|false)\b/im);
  const ntpMatch = text.match(/^\s*NTP\s*=\s*(yes|no|true|false)\b/im);
  if (syncedMatch || ntpMatch) {
    const syncedValue = syncedMatch ? syncedMatch[1].toLowerCase() : null;
    const ntpValue = ntpMatch ? ntpMatch[1].toLowerCase() : null;
    if (syncedValue === 'yes' || syncedValue === 'true') {
      return result(true, 'timedatectl-show', `NTPSynchronized=${syncedValue}`);
    }
    if (ntpValue === 'no' || ntpValue === 'false') {
      return result(false, 'timedatectl-show', `NTP=${ntpValue}`);
    }
    if (syncedValue === 'no' || syncedValue === 'false') {
      return result(false, 'timedatectl-show', `NTPSynchronized=${syncedValue}`);
    }
    if (ntpValue === 'yes' || ntpValue === 'true') {
      return result(true, 'timedatectl-show', `NTP=${ntpValue}`);
    }
  }

  const statusSynced = text.match(/^\s*System clock synchronized\s*:\s*(yes|no)\b/im);
  const statusService = text.match(/^\s*NTP service\s*:\s*(active|inactive|n\/a)\b/im);
  if (statusSynced || statusService) {
    const syncedValue = statusSynced ? statusSynced[1].toLowerCase() : null;
    const serviceValue = statusService ? statusService[1].toLowerCase() : null;
    if (syncedValue === 'yes') {
      return result(true, 'timedatectl-status', 'System clock synchronized: yes');
    }
    if (serviceValue === 'inactive' || serviceValue === 'n/a') {
      return result(false, 'timedatectl-status', `NTP service: ${serviceValue}`);
    }
    if (syncedValue === 'no') {
      return result(false, 'timedatectl-status', 'System clock synchronized: no');
    }
    if (serviceValue === 'active') {
      return result(true, 'timedatectl-status', 'NTP service: active');
    }
  }

  const lines = text
    .split(/\r?\n/)
    .map((line) => line.trim().toLowerCase())
    .filter(Boolean);
  if (lines.length > 0 && lines.length <= 2 && lines.every((line) => line === 'yes' || line === 'no')) {
    const allYes = lines.every((line) => line === 'yes');
    return result(allYes, 'timedatectl-value', lines.join(','));
  }

  return result(null, 'linux', 'indeterminate');
}

function parseMacTimeSync(output) {
  const text = typeof output === 'string' ? output : '';
  const setupMatch = text.match(/^\s*Network Time\s*:\s*(On|Off)\b/im);
  if (setupMatch) {
    const value = setupMatch[1].toLowerCase() === 'on';
    return result(value, 'systemsetup', `Network Time: ${value ? 'On' : 'Off'}`);
  }

  const launchctlMatch = text.match(/^\s*state\s*=\s*(running|not running|stopped)\b/im);
  if (launchctlMatch) {
    const state = launchctlMatch[1].toLowerCase();
    return result(state === 'running', 'launchctl-timed', `state = ${state}`);
  }

  const prefMatch = text.match(/^\s*TMAutomaticTimeOnlyEnabled\s*=\s*(1|0|true|false)\b/im);
  const rawBoolean = prefMatch ? prefMatch[1].toLowerCase() : text.trim().toLowerCase();
  if (rawBoolean === '1' || rawBoolean === 'true') {
    return result(true, 'defaults-timed', 'TMAutomaticTimeOnlyEnabled=1');
  }
  if (rawBoolean === '0' || rawBoolean === 'false') {
    return result(false, 'defaults-timed', 'TMAutomaticTimeOnlyEnabled=0');
  }

  return result(null, 'darwin', 'indeterminate');
}

async function runCommand(execFile, file, args) {
  try {
    const output = await execFile(file, args, {
      timeout: COMMAND_TIMEOUT_MS,
      windowsHide: true,
    });
    if (typeof output === 'string') {
      return output;
    }
    return String(output?.stdout ?? '');
  } catch {
    return null;
  }
}

async function tryProbes(execFile, probes, parser, fallbackSource) {
  for (const [file, args] of probes) {
    const output = await runCommand(execFile, file, args);
    if (output !== null) {
      const parsed = parser(output);
      if (parsed.synced !== null) {
        return parsed;
      }
    }
  }
  return result(null, fallbackSource, 'unavailable');
}

async function checkTimeSync({ platform = process.platform, execFile = defaultExecFile, env = process.env } = {}) {
  const overridden = parseOverride(env);
  if (overridden !== null) {
    return overridden;
  }

  if (platform === 'win32') {
    return tryProbes(
      execFile,
      [
        ['w32tm', ['/query', '/status']],
        ['sc', ['query', 'w32time']],
      ],
      parseWindowsTimeSync,
      'windows',
    );
  }

  if (platform === 'linux') {
    return tryProbes(
      execFile,
      [
        ['timedatectl', ['show', '-p', 'NTPSynchronized', '-p', 'NTP']],
        ['timedatectl', ['status']],
      ],
      parseLinuxTimeSync,
      'linux',
    );
  }

  if (platform === 'darwin') {
    return tryProbes(
      execFile,
      [
        ['defaults', ['read', '/Library/Preferences/com.apple.timed', 'TMAutomaticTimeOnlyEnabled']],
        ['launchctl', ['print', 'system/com.apple.timed']],
        ['systemsetup', ['-getusingnetworktime']],
      ],
      parseMacTimeSync,
      'darwin',
    );
  }

  return result(null, String(platform), 'unsupported platform');
}

module.exports = {
  TIME_SYNC_OFF_WARNING,
  checkTimeSync,
  parseLinuxTimeSync,
  parseMacTimeSync,
  parseWindowsTimeSync,
};
