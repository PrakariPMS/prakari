# ADR 0011: Encrypted seat traffic on the office network

- Status: Accepted. On 2026-11-25 the owner authorized completing LAN TLS (PK-298). The server TLS stack, certificate manager, DNS rebind detection, offline fallback, and reference Cloudflare Worker for `prakari-dns` are implemented in this repository.
- Date: 2026-11-12 (accepted 2026-11-25)
- Decider: project owner
- Related: [ADR 0004](0004-backup-and-replication.md) (hosted edition), [ADR 0009](0009-day-book-live-updates.md), PK-298, PK-230
- Amends: [ADR 0002](0002-office-deployment.md), decision 3 (how a browser seat reaches the server); [ADR 0007](0007-replicas-and-server-takeover.md), decision 8 (`prakari.local` becomes the fallback address, not the seat address)

## Context

Seats are browsers with nothing installed (ADR 0002). They reach the server over plain HTTP, by `prakari.local` or by its IP. The server binds one plain listener (`api/src/main.rs`, `--bind`, default `127.0.0.1:8080`). Three things follow:

- Patient data crosses the office network readable to anyone on it, and W18 asks us to state encryption in transit.
- Browsers treat the origin as insecure. PK-230 had to replace `crypto.randomUUID`, and clipboard, camera and other secure-context APIs stay shut.
- There is no HTTP/2, so a browser holds the server to 6 connections (ADR 0009).

No public certificate authority issues certificates for `.local` names or private addresses. A private authority installed on each seat is the install ADR 0002 refuses.

Plex solves this with a public hostname per server that points at the LAN address and carries a real certificate. The owner chose that model on 2026-11-10 (PK-298). Accepting this ADR commits Prakari to a domain, a DNS provider and one small service that must stay up.

## Decision

1. **One hostname per office server: `<label>.lan.<domain>`.**
   - `<domain>` is a domain Prakari registers for this alone, separate from the marketing site. Let's Encrypt's per-domain limits, and any abuse of the domain, then touch nothing else.
   - `<label>` is 8 random base32 characters issued at enrolment. It is not the office ULID. The public DNS and the certificate transparency logs show the label, never an id that appears in audit rows or APIs.
   - The A record holds the server's LAN address with a 300-second TTL.
2. **A publicly trusted certificate from Let's Encrypt, by DNS-01.**
   - The server holds its own ACME account key and runs the client.
   - For each order, it asks the Prakari service (decision 3) to publish the `_acme-challenge` TXT record, then removes it.
   - It renews at two thirds of the certificate's lifetime, or earlier when ACME Renewal Info (ARI) says so.
   - The office opens no inbound port. HTTP-01 is never used.
3. **`prakari-dns`: a Prakari-run service in its own repository.** It is the only holder of the DNS provider's API token. It offers four authenticated calls:
   - **Enrol:** spends a one-time enrolment code that the owner creates per practice, and returns the label and an office credential.
   - **Set A record:** points the office's name at its address.
   - **Set TXT record:** publishes the office's `_acme-challenge` record.
   - **Remove TXT record.**

   The office credential:
   - is a random 256-bit bearer token, stored hashed;
   - is scoped to the one label;
   - may set an A record only to an RFC 1918 or IPv6 ULA address, and only the TXT record under its own label.

   Revocation is deleting the row. Re-enrolment issues a new label.

   The DNS provider is Cloudflare, and the service runs as a Cloudflare Worker (owner, 2026-11-13). The records are DNS only, never proxied, because they point at private addresses. The Worker holds a Cloudflare API token scoped to editing DNS on the one zone. The service's protocol is documented verbatim below and implemented by the reference Cloudflare Worker in `tools/prakari-dns/worker.js`, so a fork can run its own:

   - **`POST /v1/enrol`** — Request JSON: `{ "enrolment_code": "<one-time code>" }`. Consumes the one-time enrolment code (stored hashed with SHA-256), generates an 8-character lowercase RFC 4648 base32 `<label>` (`[a-z2-7]{8}`, never an office ULID) and a random 256-bit credential (64 lowercase hex characters, stored hashed with SHA-256 and scoped to that single label). Response `200 OK`: `{ "label": "<label>", "domain": "<domain>", "hostname": "<label>.lan.<domain>", "credential": "<64-char hex>" }`. Invalid or already-used codes return `401 Unauthorized`.
   - **`PUT /v1/records/{label}/a`** — Header: `Authorization: Bearer <credential>`. Request JSON: `{ "ip": "<RFC 1918 IPv4 or IPv6 ULA>" }`. Verifies the bearer token's SHA-256 hash in constant time against `{label}`, validates that `ip` is strictly RFC 1918 (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`) or IPv6 ULA (`fc00::/7`) — refusing public, loopback, unspecified, link-local, or multicast addresses with `400 Bad Request` — and upserts a DNS-only (`proxied: false`, `ttl: 300`) `A` or `AAAA` record for `{label}.lan.<domain>`. Response `200 OK`: `{ "hostname": "<label>.lan.<domain>", "ip": "<ip>", "ttl": 300 }`.
   - **`PUT /v1/records/{label}/txt`** — Header: `Authorization: Bearer <credential>`. Request JSON: `{ "value": "<acme-dns-01-token>" }`. Verifies the label-scoped bearer token and upserts a DNS-only (`proxied: false`, `ttl: 60`) `TXT` record for `_acme-challenge.{label}.lan.<domain>`. Response `200 OK`: `{ "name": "_acme-challenge.<label>.lan.<domain>", "value": "<value>", "ttl": 60 }`.
   - **`DELETE /v1/records/{label}/txt`** — Header: `Authorization: Bearer <credential>`. Verifies the label-scoped bearer token and deletes the `_acme-challenge.{label}.lan.<domain>` `TXT` record if present. Response `200 OK`: `{ "removed": true }`.
   - Authentication errors (missing/invalid bearer token, revoked office, or token presented for a different label) return `401 Unauthorized` or `403 Forbidden`. Rate-limit errors return `429 Too Many Requests`.
4. **The server listens on HTTPS** with rustls, and reloads the certificate without a restart.
   - The Electron tray on the server PC uses `http://localhost`. The admin channel stays loopback-only (`docs/implementation.md`).
   - A plain-HTTP request from the LAN, by IP or by `prakari.local`, gets a 302 to `https://<label>.lan.<domain>`, as long as the server's last self-check succeeded (decision 7).
   - No HSTS header is sent. An expired certificate therefore produces a browser warning the user can pass, not a locked door.
5. **Setup detects DNS rebind protection.**
   - After enrolment, the server resolves its own name twice: through the system resolver, and through a public resolver over DoH.
   - A public answer paired with an empty or refused local answer means the router drops private addresses.
   - Setup then names the router family if it can, and shows the fix: add `<domain>` to the router's rebind exception list (dnsmasq `rebind-domain-ok`, Fritz!Box DNS-Rebind-Schutz, pfSense/OPNsense domain override), or point the LAN's DHCP at a public resolver.
   - Until the router is fixed, seats use the fallback in decision 7.
6. **A LAN address change updates the record.** The server watches its interfaces and posts the new address within a minute, and seats catch up within the TTL. Setup recommends a DHCP reservation for the server PC, so this is rare.
7. **Offline fallback.**
   - Every 5 minutes, the server resolves its own name through the system resolver.
   - While that fails (internet down, rebind protection, service gone), plain HTTP by IP or by `prakari.local` is served instead of redirected, with the banner "Office traffic is unencrypted until the internet returns."
   - Seats that still have the name cached keep using HTTPS, because the certificate stays valid without any outside call.
   - Nothing in the office depends on the service between renewals.
8. **Renewal failure.**
   - The server retries daily.
   - Once a renewal has failed and fewer than 21 days remain, the tray shows a warning and the UI shows a banner to administrators. The warning gives the reason: service unreachable, DNS not propagated, or rate limited.
   - At expiry, the browser warns and the user can proceed (decision 4), and the fallback in decision 7 still applies.
   - The practice keeps working throughout. The only loss is the padlock.
9. **Files and takeover.**
   - The account key, office credential, certificate and private key live in `<db>.tls/` beside the database, mode 0600, like `<db>.admin`.
   - The server copies that folder to replicas with each snapshot (ADR 0007 decision 2). A promoted replica (decision 9 there) therefore keeps the name and certificate, and only posts its own address.
   - ADR 0007's open question about keys on replicas covers this folder.
10. **Hosted edition.** A hosted practice (ADR 0004) has a public address and an ordinary hostname under the same domain, validated the same way. It has no `lan.` record, no rebind case and no offline case, because a hosted building without internet cannot work anyway (ADR 0004 decision 10).
11. **PK-230's `newIdempotencyKey` helper stays.** Seats become secure contexts, but the fallback in decision 7 is still a plain-HTTP origin.

## Alternatives considered

- **Private CA, with its root installed on each seat.** No domain and no service, and it works offline. Rejected: it needs a per-seat install, and a root that must be rotated, and removed when a seat is retired.
- **Self-signed certificate, with one trust click per seat.** The cheapest option; nothing to run. Rejected: Chrome's bypass is per certificate and expires, so the click recurs at every renewal on every seat, and W18's statement would read "self-signed, user-bypassed".
- **Plain HTTP with a documented risk.** Common on legacy LAN office installs (PK-230). Rejected: it fails W18 and keeps seats insecure contexts. It remains the offline fallback (decision 7), and the owner's cheapest exit if the running costs below are refused.
- **A wildcard per office, with the address encoded in the name** (`192-168-1-5.<label>...`, Plex's exact shape). This removes the A-record write. Rejected: the seat URL changes with the address, which breaks bookmarks.
- **Giving each office a scoped DNS-provider token directly.** Provider tokens scope to a zone, not a record, so one stolen token could rewrite every office. That gap is the whole reason the service exists.

## Consequences

- **What Prakari operates and pays for.** These are estimates, to check before buying:

  | Item | Cost |
  |---|---|
  | Domain | About $10–20 a year |
  | DNS: Cloudflare Free | $0, with 200 records per new zone, so roughly 190 offices |
  | DNS: Cloudflare Pro | About $20–25 a month, 3,500 records |
  | DNS: Route 53 | $0.50 per zone a month plus $0.40 per million queries; 10,000 records; under $1 a month for 1,000 offices |
  | The service | $0 on a serverless free tier, or $5–12 a month on a small VM |
  | Let's Encrypt | Free |

  The total is about $10–20 a year at the start, and under $400 a year at 1,000 offices. The real cost is attention: someone must notice the service is down within the 60-day slack a renewal leaves.
- **Rate limits.**
  - Let's Encrypt allows 50 new certificates per registered domain per week. Renewals coordinated by ARI are exempt from all limits, and even renewals without ARI skip this one. The cap therefore binds onboarding, not steady state.
  - At 10 or 100 offices, nothing binds. At 1,000 offices, steady renewal is about 117 certificates a week. That is fine with ARI and over the cap without it, so the client must implement ARI.
  - More than 50 new offices in one week needs the free rate-limit adjustment form, which takes weeks to process.
  - Five certificates per week per exact name caps re-issue after a lost key.
  - Public certificate lifetimes fall to 100 days in March 2027 and 47 days in March 2029 (CA/B Forum SC-081). The two-thirds rule in decision 2 absorbs that without a change here.
- **What the public DNS reveals.**
  - Anyone can read that `<label>.lan.<domain>` points to a private address such as `192.168.50.250`, and the certificate logs list every label.
  - A private address is unreachable from outside, and says only the shape of the subnet. The label says nothing about the practice.
  - The full list of labels reveals how many offices exist, which is acceptable.
- **A stolen office credential.**
  - It lets an attacker publish a certificate for that one label and point it at a private address. To use it, they must already be on that office's LAN.
  - It cannot point the name at a public address, so it cannot host a phishing page.
  - Revocation is one row in the service plus an ACME revoke with the office's account key. Re-enrolment gives the office a new label, so bookmarks change once.
- Seats gain HTTP/2, so the 6-connection limit in ADR 0009 goes away, and they gain the secure-context APIs. ADR 0007 decision 8 still announces `prakari.local`, but as the fallback address, not the one on the bookmark.
- Setup grows four steps: the enrolment code, the rebind check, DHCP reservation advice, and the first certificate. A fresh office cannot get its first certificate while the internet is down, so it runs on the fallback until it can.
- The service is a second thing Prakari runs, with a provider account and an API token to protect. A fork of the AGPL core must run its own, or use the fallback.

## Open

- Which domain the owner registers. Nothing is bought until the owner reopens this ADR.
- The Cloudflare Free plan's DNS record cap. The figure above (200 records for a new zone) is unconfirmed; check it in the dashboard before relying on it.
- Whether the Windows resolver and Chrome honour a 300-second TTL or cache longer, which would lengthen the stale window after an address change.
- Which router families on US small-office networks ship with rebind protection on by default. The Fritz!Box, pfSense and OPNsense cases are known.
- Whether the Rust ACME crate chosen for the server supports ARI. Decision 2 depends on it at scale.
