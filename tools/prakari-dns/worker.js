const BASE32_ALPHABET = 'abcdefghijklmnopqrstuvwxyz234567';
const LABEL_LENGTH = 8;
const TOKEN_BYTES = 32;
const A_RECORD_TTL = 300;
const TXT_RECORD_TTL = 60;
const CLOUDFLARE_API_BASE = 'https://api.cloudflare.com/client/v4';
const LABEL_PATTERN = /^[a-z2-7]{8}$/;

function jsonResponse(body, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json; charset=utf-8' },
  });
}

async function sha256Hex(text) {
  const bytes = new TextEncoder().encode(text);
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

function constantTimeEqual(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string' || a.length !== b.length) {
    return false;
  }
  let diff = 0;
  for (let i = 0; i < a.length; i += 1) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

function generateLabel() {
  const bytes = new Uint8Array(LABEL_LENGTH);
  crypto.getRandomValues(bytes);
  let label = '';
  for (let i = 0; i < LABEL_LENGTH; i += 1) {
    label += BASE32_ALPHABET[bytes[i] & 31];
  }
  return label;
}

function generateToken() {
  const bytes = new Uint8Array(TOKEN_BYTES);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

function parseIpv4(ip) {
  const parts = ip.split('.');
  if (parts.length !== 4) return null;
  const octets = [];
  for (const part of parts) {
    if (!/^(0|[1-9]\d{0,2})$/.test(part)) return null;
    const value = Number(part);
    if (value < 0 || value > 255) return null;
    octets.push(value);
  }
  return octets;
}

function isRfc1918Ipv4(ip) {
  const o = parseIpv4(ip);
  if (!o) return false;
  if (o[0] === 10) return true;
  if (o[0] === 172 && o[1] >= 16 && o[1] <= 31) return true;
  if (o[0] === 192 && o[1] === 168) return true;
  return false;
}

function parseIpv6Hextets(ip) {
  if (ip.includes('.')) return null;
  const halves = ip.split('::');
  if (halves.length > 2) return null;
  const left = halves[0] === '' ? [] : halves[0].split(':');
  const right = halves.length === 2 && halves[1] !== '' ? halves[1].split(':') : [];
  if (halves.length === 1 && left.length !== 8) return null;
  if (halves.length === 2 && left.length + right.length >= 8) return null;
  const parseGroup = (group) => {
    if (!/^[0-9a-fA-F]{1,4}$/.test(group)) return null;
    return parseInt(group, 16);
  };
  const parsedLeft = left.map(parseGroup);
  const parsedRight = right.map(parseGroup);
  if (parsedLeft.includes(null) || parsedRight.includes(null)) return null;
  const missing = 8 - parsedLeft.length - parsedRight.length;
  return [...parsedLeft, ...Array(missing).fill(0), ...parsedRight];
}

function isIpv6Ula(ip) {
  const hextets = parseIpv6Hextets(ip);
  if (!hextets) return false;
  return (hextets[0] & 0xfe00) === 0xfc00;
}

function classifyPrivateLanIp(ip) {
  if (typeof ip !== 'string') return null;
  const trimmed = ip.trim();
  if (isRfc1918Ipv4(trimmed)) return { ip: trimmed, recordType: 'A' };
  if (isIpv6Ula(trimmed)) return { ip: trimmed, recordType: 'AAAA' };
  return null;
}

function bearerToken(request) {
  const header = request.headers.get('authorization');
  if (!header || !header.startsWith('Bearer ')) return null;
  const token = header.slice('Bearer '.length).trim();
  return token.length > 0 ? token : null;
}

async function authenticateOffice(request, env, label) {
  if (!LABEL_PATTERN.test(label)) {
    return { error: jsonResponse({ error: 'invalid_label' }, 400) };
  }
  const token = bearerToken(request);
  if (!token) {
    return { error: jsonResponse({ error: 'unauthorized' }, 401) };
  }
  const raw = await env.KV.get(`office:${label}`);
  if (!raw) {
    return { error: jsonResponse({ error: 'unauthorized' }, 401) };
  }
  const office = JSON.parse(raw);
  const offeredHash = await sha256Hex(token);
  if (!constantTimeEqual(offeredHash, office.token_hash)) {
    return { error: jsonResponse({ error: 'forbidden' }, 403) };
  }
  return { office };
}

async function cloudflareRequest(env, method, path, payload) {
  const response = await fetch(`${CLOUDFLARE_API_BASE}${path}`, {
    method,
    headers: {
      authorization: `Bearer ${env.CF_API_TOKEN}`,
      'content-type': 'application/json',
    },
    body: payload === undefined ? undefined : JSON.stringify(payload),
  });
  const data = await response.json();
  if (!response.ok || !data.success) {
    const status = response.status === 429 ? 429 : 502;
    return { error: jsonResponse({ error: 'dns_provider_error' }, status) };
  }
  return { result: data.result };
}

async function upsertDnsRecord(env, existingId, record) {
  const body = { ...record, proxied: false };
  if (existingId) {
    const updated = await cloudflareRequest(
      env,
      'PUT',
      `/zones/${env.CF_ZONE_ID}/dns_records/${existingId}`,
      body,
    );
    if (!updated.error) return updated;
  }
  return cloudflareRequest(env, 'POST', `/zones/${env.CF_ZONE_ID}/dns_records`, body);
}

async function readJsonBody(request) {
  try {
    return await request.json();
  } catch {
    return null;
  }
}

async function handleEnrol(request, env) {
  const body = await readJsonBody(request);
  if (!body || typeof body.enrolment_code !== 'string' || body.enrolment_code.trim() === '') {
    return jsonResponse({ error: 'invalid_request' }, 400);
  }
  const codeHash = await sha256Hex(body.enrolment_code.trim());
  const enrolKey = `enrol:${codeHash}`;
  const pending = await env.KV.get(enrolKey);
  if (!pending) {
    return jsonResponse({ error: 'invalid_enrolment_code' }, 401);
  }
  await env.KV.delete(enrolKey);
  let label = generateLabel();
  for (let attempt = 0; attempt < 5; attempt += 1) {
    const taken = await env.KV.get(`office:${label}`);
    if (!taken) break;
    label = generateLabel();
  }
  const credential = generateToken();
  const tokenHash = await sha256Hex(credential);
  const domain = env.PRAKARI_LAN_DOMAIN;
  const hostname = `${label}.lan.${domain}`;
  const officeRecord = {
    label,
    domain,
    token_hash: tokenHash,
    a_record_id: null,
    a_record_type: null,
    txt_record_id: null,
  };
  await env.KV.put(`office:${label}`, JSON.stringify(officeRecord));
  return jsonResponse({ label, domain, hostname, credential }, 200);
}

async function handleSetARecord(request, env, label) {
  const auth = await authenticateOffice(request, env, label);
  if (auth.error) return auth.error;
  const body = await readJsonBody(request);
  const classified = classifyPrivateLanIp(body && body.ip);
  if (!classified) {
    return jsonResponse({ error: 'non_private_ip' }, 400);
  }
  const office = auth.office;
  const hostname = `${label}.lan.${office.domain}`;
  if (office.a_record_id && office.a_record_type && office.a_record_type !== classified.recordType) {
    await cloudflareRequest(env, 'DELETE', `/zones/${env.CF_ZONE_ID}/dns_records/${office.a_record_id}`);
    office.a_record_id = null;
  }
  const upserted = await upsertDnsRecord(env, office.a_record_id, {
    type: classified.recordType,
    name: hostname,
    content: classified.ip,
    ttl: A_RECORD_TTL,
  });
  if (upserted.error) return upserted.error;
  office.a_record_id = upserted.result.id;
  office.a_record_type = classified.recordType;
  await env.KV.put(`office:${label}`, JSON.stringify(office));
  return jsonResponse({ hostname, ip: classified.ip, ttl: A_RECORD_TTL }, 200);
}

async function handleSetTxtRecord(request, env, label) {
  const auth = await authenticateOffice(request, env, label);
  if (auth.error) return auth.error;
  const body = await readJsonBody(request);
  if (!body || typeof body.value !== 'string' || body.value.trim() === '') {
    return jsonResponse({ error: 'invalid_txt_value' }, 400);
  }
  const office = auth.office;
  const name = `_acme-challenge.${label}.lan.${office.domain}`;
  const value = body.value.trim();
  const upserted = await upsertDnsRecord(env, office.txt_record_id, {
    type: 'TXT',
    name,
    content: JSON.stringify(value),
    ttl: TXT_RECORD_TTL,
  });
  if (upserted.error) return upserted.error;
  office.txt_record_id = upserted.result.id;
  await env.KV.put(`office:${label}`, JSON.stringify(office));
  return jsonResponse({ name, value, ttl: TXT_RECORD_TTL }, 200);
}

async function handleRemoveTxtRecord(request, env, label) {
  const auth = await authenticateOffice(request, env, label);
  if (auth.error) return auth.error;
  const office = auth.office;
  if (office.txt_record_id) {
    const deleted = await cloudflareRequest(
      env,
      'DELETE',
      `/zones/${env.CF_ZONE_ID}/dns_records/${office.txt_record_id}`,
    );
    if (deleted.error) return deleted.error;
    office.txt_record_id = null;
    await env.KV.put(`office:${label}`, JSON.stringify(office));
  }
  return jsonResponse({ removed: true }, 200);
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const path = url.pathname;
    if (request.method === 'POST' && path === '/v1/enrol') {
      return handleEnrol(request, env);
    }
    const aMatch = path.match(/^\/v1\/records\/([^/]+)\/a$/);
    if (aMatch && request.method === 'PUT') {
      return handleSetARecord(request, env, aMatch[1]);
    }
    const txtMatch = path.match(/^\/v1\/records\/([^/]+)\/txt$/);
    if (txtMatch && request.method === 'PUT') {
      return handleSetTxtRecord(request, env, txtMatch[1]);
    }
    if (txtMatch && request.method === 'DELETE') {
      return handleRemoveTxtRecord(request, env, txtMatch[1]);
    }
    return jsonResponse({ error: 'not_found' }, 404);
  },
};
