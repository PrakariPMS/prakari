const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { afterEach, beforeEach, describe, test } = require('node:test');
const { DEFAULT_SERVER_URL, resolveServerUrl } = require('../src/config');

describe('server url resolution', () => {
  let directory;

  beforeEach(() => {
    directory = fs.mkdtempSync(path.join(os.tmpdir(), 'prakari-config-'));
  });

  afterEach(() => {
    fs.rmSync(directory, { recursive: true, force: true });
  });

  test('the environment overrides config.json, which overrides the default', () => {
    assert.equal(resolveServerUrl({}, directory), DEFAULT_SERVER_URL);

    fs.writeFileSync(path.join(directory, 'config.json'), JSON.stringify({ serverUrl: 'http://10.0.0.5:9000' }));
    assert.equal(resolveServerUrl({}, directory), 'http://10.0.0.5:9000');
    assert.equal(
      resolveServerUrl({ PRAKARI_SERVER_URL: 'http://10.0.0.6:9001' }, directory),
      'http://10.0.0.6:9001',
    );
  });

  test('a malformed config.json falls back to the default', () => {
    fs.writeFileSync(path.join(directory, 'config.json'), '{not json');
    assert.equal(resolveServerUrl({}, directory), DEFAULT_SERVER_URL);
  });
});
