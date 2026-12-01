# ADR 0015: Second factor and session record

- Status: Accepted
- Date: 2026-11-24
- Decider: project director (on behalf of the project owner)

## Context

Workflow scenario W18-04 requires a second authentication factor for sign-ins outside the practice network, a recorded session with device and location, and the ability for the security officer to review and revoke active sessions.

Prakari runs on-premises over plain HTTP on the office LAN (ADR 0011 is deferred). Remote access reaches the server through a VPN, and the practice has no SMS or email gateway dependency.

## Decision

1. **Authenticator app (TOTP, RFC 6238).** Second-factor verification uses 6-digit SHA-1 TOTP codes with a 30-second step and a 160-bit (32-character uppercase Base32) secret stored in `user_second_factor`. Verification accepts step `t - 1`, `t`, and `t + 1` and stores `last_step` so a code at the same or an earlier step is refused as a replay. Wrong codes count toward the existing 5-failure / 15-minute lockout on `user_credential` and write `second_factor` rows to `audit_event`.
2. **Office networks (`--office-network <cidr>`).** The server compares the canonical peer IP against a configured CIDR list (repeatable `--office-network`; default loopback `127.0.0.0/8`, `::1/128`, RFC 1918 `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, and `fc00::/7`). A practice running a VPN passes `--office-network` for its LAN subnets only so VPN addresses are treated as outside the office and require the second factor.
3. **Office-only enrolment and admin clearing.** Any signed-in user can enrol their own second factor from an office computer (`Setup, Second factor`, `s t`: `POST /api/me/second-factor/start` and `POST /api/me/second-factor`, audited as `enroll_second_factor`). Enrolment outside the office is refused. Clearing a user's second factor (`Setup, Users`, `s u f`: `POST /api/users/{id}/clear-second-factor`) requires `users.manage`, plus `security.admin` when the target holds `security.admin` or an unassignable role.
4. **Sessions stay in memory with an append-only record in SQLite.** Cookie tokens remain in server memory only (`api/src/session.rs`) so requests do not write to SQLite on every call. Each sign-in inserts an open row in `user_session` with peer address, browser name parsed from `User-Agent`, `outside_office`, and `second_factor` (`CHECK (outside_office = 0 OR second_factor = 1)`). `user_session` rows cannot be deleted and their end (`ended_at`, `ended_by`, `end_reason`) can be written at most once. Startup closes orphaned open rows as `server_restart`. `Setup, Sessions` (`s e`, `users.manage`) lists open sessions newest first with address and `office` or `outside` location (no external geolocation database) and lets authorized staff revoke another user's session immediately (`POST /api/sessions/{id}/end`).
5. **Secret storage.** `user_second_factor.secret` is stored unencrypted in the SQLite file alongside the rest of the practice database, which is already unencrypted at rest on disk.

## Consequences

- No third-party SMS, email, or geolocation service is needed.
- Practices using a VPN must pass `--office-network` leaving out the VPN subnet so remote staff are challenged for a second factor.
- A lost authenticator device is recovered by an office manager (or `security.admin` for protected accounts) clearing the second factor via `s u f`, after which the staff member re-enrols on an office computer.
- Replaying a TOTP code or signing in from outside without enrolment is refused with plain-English staff sentences; in-memory challenges expire after 5 minutes and bind to user and peer address.
