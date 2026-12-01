# `prakari-dns` Reference Cloudflare Worker

Reference implementation of the `prakari-dns` service described in [ADR 0011](../../docs/adr/0011-lan-tls.md). It is the only component that holds the Cloudflare DNS API token. Each enrolled office receives a random 8-character lowercase base32 label (`[a-z2-7]{8}`, never an office ULID) and a random 256-bit bearer credential stored as a SHA-256 hex digest scoped strictly to that label.

All DNS records created by this Worker use `proxied: false` (DNS only), because they point at RFC 1918 IPv4 or IPv6 ULA addresses on the office LAN.

## Environment & KV Bindings

Configure these bindings on the Cloudflare Worker:

| Binding | Kind | Purpose |
|---|---|---|
| `KV` | KV Namespace | Stores one-time enrolment hashes (`enrol:<sha256>`) and per-office state (`office:<label>`). |
| `CF_API_TOKEN` | Secret | Cloudflare API token scoped strictly to `Zone:DNS:Edit` on the dedicated LAN TLS zone. |
| `CF_ZONE_ID` | Env var | Cloudflare zone ID for `PRAKARI_LAN_DOMAIN`. |
| `PRAKARI_LAN_DOMAIN` | Env var | Dedicated domain registered for office LAN TLS (e.g. `prakari-lan.example`). |

## Provisioning & Revocation

- **Provision a one-time enrolment code:** generate a random code, compute its lowercase SHA-256 hex digest, and write KV key `enrol:<sha256>` with value `"1"` (with an optional TTL). The code is deleted on first successful `POST /v1/enrol`.
- **Revoke an office credential:** delete KV key `office:<label>` (and optionally delete the office's DNS record). Re-enrolling the practice issues a new label and credential.

## HTTP Protocol

1. **`POST /v1/enrol`**
   - Body: `{ "enrolment_code": "<one-time code>" }`
   - `200 OK`: `{ "label": "<8 base32 chars>", "domain": "<domain>", "hostname": "<label>.lan.<domain>", "credential": "<64-char hex>" }`
   - `401 Unauthorized`: invalid or already-spent code.

2. **`PUT /v1/records/{label}/a`**
   - Header: `Authorization: Bearer <credential>`
   - Body: `{ "ip": "<RFC 1918 IPv4 or IPv6 ULA>" }`
   - Enforces strictly RFC 1918 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or IPv6 ULA (`fc00::/7`); rejects public, loopback, link-local, unspecified, and multicast addresses with `400 Bad Request`.
   - Upserts a DNS-only (`proxied: false`, `ttl: 300`) `A` or `AAAA` record for `{label}.lan.<domain>`.
   - `200 OK`: `{ "hostname": "<label>.lan.<domain>", "ip": "<ip>", "ttl": 300 }`

3. **`PUT /v1/records/{label}/txt`**
   - Header: `Authorization: Bearer <credential>`
   - Body: `{ "value": "<acme-dns-01-token>" }`
   - Upserts a DNS-only (`proxied: false`, `ttl: 60`) `TXT` record for `_acme-challenge.{label}.lan.<domain>`.
   - `200 OK`: `{ "name": "_acme-challenge.<label>.lan.<domain>", "value": "<value>", "ttl": 60 }`

4. **`DELETE /v1/records/{label}/txt`**
   - Header: `Authorization: Bearer <credential>`
   - Deletes the `_acme-challenge.{label}.lan.<domain>` `TXT` record if present.
   - `200 OK`: `{ "removed": true }`
