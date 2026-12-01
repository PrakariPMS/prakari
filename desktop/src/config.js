const fs = require('node:fs');
const path = require('node:path');

const DEFAULT_SERVER_URL = 'http://127.0.0.1:8080';

function readConfigFile(directory) {
  try {
    return JSON.parse(fs.readFileSync(path.join(directory, 'config.json'), 'utf8'));
  } catch {
    return {};
  }
}

function resolveServerUrl(env, directory) {
  const fromEnv = env.PRAKARI_SERVER_URL;
  if (typeof fromEnv === 'string' && fromEnv.trim() !== '') {
    return fromEnv.trim();
  }
  const fromFile = readConfigFile(directory).serverUrl;
  if (typeof fromFile === 'string' && fromFile.trim() !== '') {
    return fromFile.trim();
  }
  return DEFAULT_SERVER_URL;
}

module.exports = { DEFAULT_SERVER_URL, resolveServerUrl };
