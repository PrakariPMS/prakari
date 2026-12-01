# ADR 0016: Offline office mode clock skew

- Status: Accepted
- Date: 2026-11-25
- Decider: project director (on behalf of the project owner)
- Relates to: [ADR 0004](0004-backup-and-replication.md), [ADR 0007](0007-replicas-and-server-takeover.md)

## Context

In offline office mode an office PC accepts commands locally while disconnected from the hosted practice server and later replays those commands onto the hosted server. The office PC's wall clock can drift ahead of or behind the hosted server's clock.

Single-server startup already checks the local clock against stored work with a 2-minute tolerance (`server_clock::TOLERANCE`). When an office PC writes commands offline with an unmeasured or severely skewed clock, replayed commands carry shifted `received_at` instants that can scramble command ordering, building-day assignment, audit timelines, and financial cutoffs.

## Decision

1. **Heartbeat clock-skew measurement (`office_heartbeat`).** Each heartbeat from an office PC to the hosted server submits `office_id`, `office_pc_id`, and `office_clock_utc` (strict RFC 3339 UTC instant). The hosted server pairs it with `server_clock_utc = db.now_utc()`, computes the signed skew `skew_ms = office_clock_utc - server_clock_utc` (positive when the office PC is ahead, negative when behind), compares `|skew_ms| > limit_ms`, and appends an immutable row to `office_heartbeat` (`STRICT, WITHOUT ROWID`, protected by `BEFORE UPDATE` and `BEFORE DELETE` triggers).
2. **Two-minute limit (`OFFLINE_SKEW_LIMIT_MS = 120_000`).** Matching `server_clock::TOLERANCE`, the default maximum allowable skew is 120,000 ms (2 minutes) in either direction. When `|skew_ms| > limit_ms`, `exceeds_limit = 1`, `offline_writes_blocked = true`, and the status response includes a plain-English `tray_warning` naming the office PC, the measured skew in minutes/seconds (ahead or behind), and the 2-minute limit so the desktop tray instructs staff to sync the PC clock before working offline.
3. **Refuse offline writes above limit.** A `Db` running in offline mode carries an explicit `OfflineMode { office_pc_id, skew_ms, limit_ms }` context (default `None` in online mode). Inside `commands::run`, after authentication, permission checks, and idempotency lookup, if `|skew_ms| > limit_ms` (or `limit_ms <= 0`) the runner refuses before inserting a `command` row or running the write, returning `CommandError::OfflineClockSkewExceeded { office_pc_id, skew_ms, limit_ms }` and recording a `failed` audit event. HTTP write routes map this refusal to `409 Conflict` with error code `offline_clock_skew_exceeded` and `{ error, message, office_pc_id, skew_ms, limit_ms }`.
4. **Record `offline_clock_skew_ms` on every offline command.** `command` carries nullable `offline_clock_skew_ms INTEGER`. Normal online commands leave it `NULL`. Every command accepted in offline mode (`|skew_ms| <= limit_ms`) persists the last measured signed `skew_ms` on its `command` row.
5. **Replay instant correction and flagging.** Replay tooling inspects offline commands via `offline_clock::replay_offline_command_instants` (`GET /api/offline/commands`), which reads every `command` with `offline_clock_skew_ms IS NOT NULL`, computes `corrected_received_at = raw_received_at - Duration::milliseconds(skew_ms)` to map office-clock timestamps back onto server time, and sets `flagged = |skew_ms| >= threshold` (default `OFFLINE_SKEW_FLAG_THRESHOLD_MS = 5_000` ms, overridable per query) so replay can correct or flag shifted timestamps.
6. **Authorization and audit.** Recording heartbeats (`POST /api/offline/heartbeat`), reading clock status or heartbeat history (`GET /api/offline/clock-status`, `office_clock_status`, `list_office_heartbeats`), and inspecting offline command instants (`GET /api/offline/commands`) require `security.admin` checked before any resource lookup and write audit rows on both success and denial.

## Consequences

- Online deployments (`offline_mode == None`) behave identically to before, leaving `command.offline_clock_skew_ms` `NULL`.
- An office PC whose clock drifts more than 2 minutes ahead or behind the hosted server cannot accumulate mis-timestamped offline commands; staff see an explicit tray explanation naming the measured skew and the 2-minute limit.
- Accepted offline commands remain permanently traceable to their last measured clock skew, enabling deterministic timestamp correction and review during replay without mutating the immutable `command` history.
