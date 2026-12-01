# ADR 0009: The day book learns of other workstations' changes by server push

- Status: Accepted (owner, 2026-11-09)
- Date: 2026-11-09
- Decider: project owner
- Related: [ADR 0001](0001-frontend-architecture.md) decision 2, [ADR 0005](0005-event-store-access.md), [ADR 0007](0007-replicas-and-server-takeover.md), [ADR 0008](0008-explicit-lifecycles.md), PK-265

## Context

`ui/src/lib/DayBook.svelte` re-reads only after its own writes. A change made at another seat stays invisible until reload, and acting on a stale card meets the server's refusal. On 2026-11-09 the owner chose server push over polling, refresh on focus and a manual refresh key. The owner also set a standing rule: choose the simplest option that gets the job done.

The day book is one read, `GET /api/day-book`. Week view makes seven of them. The read checks `schedule.view`, writes a read audit per patient at most once per user, action and UTC day, and differs per user (`allowed_actions`, the reader's `undo_event_id`).

The server runs all database work as jobs, one after another, on one connection (`api/src/store.rs`). Writes are commands run through `commands::run_as` (ADR 0005). Reads write too: chart reads append audit rows, and day-book reads append rows subject to the PK-219 rule below. Today `prakari-admin` opens its own writable connection. Backups and the scheduled snapshots open the live file read-write through `open_prakari_connection` (`src/backup.rs`). Sessions live in memory, with a 30-minute idle timeout that every authenticated request extends. The server has no TLS, so a browser allows 6 connections to it.

## Decision

### One writer

1. **The live database has exactly one writable connection:** the store's while the server runs, and `prakari-admin`'s while it is stopped. Backup only reads. Any new writer goes through the store.
   - **Admin.** `prakari-admin` first tries `ServerLock`. If it gets the lock, it opens the database directly and holds the lock until it closes. If the server holds the lock, admin sends the command over the admin channel, and the server runs the same core function on the store connection. A deactivation sent this way also closes the user's sessions. `restore` keeps its own `ServerLock`.
   - **The admin channel is loopback HTTP with a token file.** The server binds a second listener on `127.0.0.1` only, on a free port. At startup it writes the port and a random token to `<db>.admin`, readable only by its own account. Admin sends the token as a bearer header, and the server compares it in constant time. Admin keeps the authority it has today: whoever can read files beside the database. An Owner password would block recovery from a forgotten one. A local socket needs separate Unix and Windows implementations.
   - **Backup is read-only.** `copy_and_check` opens its source with `SQLITE_OPEN_READ_ONLY` instead of `open_prakari_connection`. That covers `prakari-admin backup` and the scheduled snapshots. A read-only connection cannot commit or checkpoint. With the server stopped, it needs `-wal` and `-shm` to exist or a folder where they can be created. It keeps the 5 s busy timeout.

### The signal

2. **A committed command bumps one server-wide number.** `Db::in_transaction` nests with savepoints, so a successful `run_as` inside an enclosing transaction has not committed yet. A chart entry runs several commands in one transaction and rolls them all back if one refuses (`api/src/app.rs`). The count is therefore taken only at the outermost commit:
   - When `commands::execute` inserts a `command` row, it sets a "wrote a command" mark on `Db`.
   - Each `in_transaction` saves the mark when it starts and restores it if it rolls back.
   - When the outermost transaction commits with the mark set, it increments `committed_commands` and clears the mark.

   After each job the store compares `committed_commands` with its value before the job. If it moved, the store increments the server-wide `version` and broadcasts `event: changed {version}` on a `tokio::sync::broadcast` channel, before it takes the next job. A read queued behind a write therefore sees the new version.
   - Reads, idempotent replays and refused commands write no `command` row, so they never signal.
   - The connection's `total_changes()` would not work. Day-book reads can write audit rows, so a read could signal again.
3. **The client re-reads what it shows.** The signal carries no data. The day book re-reads through the existing `GET /api/day-book`, seven reads in week view. Permissions, privacy and the PK-219 audit check stay in that one read. `DayBookPayload` gains `version`, read in the same job as the book.

### Transport, access, versions

4. **Server-Sent Events.** `GET /api/changes` returns `text/event-stream` through axum's `Sse`. `EventSource` reconnects by itself and sends the same-origin cookie.
5. **Access is checked at connect and every 25 s.** At connect the handler requires `schedule.view` at any office and answers 401 or 403 before the stream starts. The stream sends `event: ping` every 25 s. Each ping runs one store job that repeats the session check, `sign_in`, and `schedule.view`. A failed check sends `event: signed_out` or `event: forbidden` and ends the stream. Revocation, including expiry over time, therefore takes effect within 25 s plus the wait in the store queue. The checks write no audit.
6. **Background requests never extend a session.** `/api/changes` looks the session up without extending it (a new `Sessions::peek`). So does any request with `Prakari-Background: 1`, which the client sends on re-reads caused by signals and on `GET /api/session` probes. The stream keeps its token, so a sign-out with that cookie ends it at the next ping. A day book that is only watched therefore signs out after the idle timeout, as the owner intends for privacy.
   - On `signed_out` the client closes the `EventSource`, discards the book and pending responses, and calls `onsignedout()`.
   - When `EventSource` closes on an HTTP error, the client probes `GET /api/session`. A 401 is handled as `signed_out`. Anything else reconnects, backing off from 1 s to 30 s with jitter.
7. **Versions stay minimal.** On connect the stream first subscribes to the broadcast, then reads the version in a store job and sends `hello {boot, version}`. `boot` is a ULID made at server start. Subscribing first means no change falls between the two.
   - The client re-reads on every `hello`, on a `changed` above the version it holds, when the page becomes visible again, on navigation, and at local midnight, because `allowed_actions` depends on the date.
   - One re-read runs at a time. A signal during a read sets a dirty flag, and the client reads once more afterwards.
   - A response for an office, date or session no longer shown is ignored.
   - A watchdog reopens a stream that has been silent for 60 s. `ping` is a named event because comment lines never reach `EventSource`.
8. **One stream per browser.** A tab with a visible day book requests a Web Lock. The holder opens the stream and relays its events to the other tabs over a `BroadcastChannel`. When the holder closes or is hidden, it releases the lock and a waiting tab takes over. Each tab makes its own re-reads. Without Web Locks or `BroadcastChannel`, each tab opens its own stream.

### The screen

9. **A refresh replaces the book as `refreshBook()` does now.** The selection, open menus and the command bar's unsent quick line survive. Menu rows are rebuilt from the new card's `allowed_actions` (ADR 0008). A drag holds the re-read until the drop or Escape. The Undo toast's button shows only while the refreshed card's `undo_event_id` still equals the toast's event.
10. **Changes say who made them.** Each card gains `last_change: {event_id, kind, user_id, user_name, at} | null`, taken from the visit's latest `appointment_event` that has not been undone.
    - After a re-read, the client compares each card with the book it last showed. A card that is new or differs, and whose `last_change.user_id` is not the viewer, gets a "Changed" chip and an accent outline. The highlight clears when the card is selected or after 60 s.
    - The side panel names the change, for example "Moved by Front Desk 2 at 10:42". A change with no event reads "Changed at another workstation."
    - Patient names in notices follow the Privacy view.
    - When the selected visit has left the day, the selection clears and the status line shows "No longer on this day."
11. **A new boot is announced.** When a page that has already had a `hello` sees a new boot, it shows "The server restarted or changed. Work from the last few minutes may be missing." The banner shows once per boot until dismissed, and the dismissed boot is kept in `localStorage`.

### Takeover and scope

12. **Takeover inherits ADR 0007's limits.** Replicas serve no browsers. Clients reconnect to `prakari.local`, sign in again, and see the boot banner. An old server that is still running is not fenced.
13. **The day book only.** Live updates for the chart are deferred.

### Tests

14. **Server.**
    - Each command that changes a day, and an admin write sent through the channel, produces exactly one `changed`.
    - A chart entry whose first command succeeds and whose second refuses produces no `changed`.
    - A day-book read (which can write audit rows), an idempotent replay and a refused command produce none.
    - A write between subscribing and `hello` is not lost.
    - A ping ends the stream after a same-cookie sign-out or a lost role. Background requests leave the idle time unchanged.
    - Admin uses the channel while the server holds `ServerLock`. The channel refuses a wrong token and is not on the LAN address. A backup taken while the server runs causes no signal and no write.
15. **Client.** Unit tests cover the re-read rules, a signal during a read (exactly one follow-up), a stale response, no highlight for the viewer's own change, the boot banner, and hand-over of the shared stream.
16. **Browser.** An agent-browser test opens two sessions, `prakari-live-a` and `prakari-live-b` (added to `SESSIONS` in `ui/browser-tests/run.ts`), as two demo users on one office and date.
    - B sets a `window` marker and selects a card. A books, cancels and marks a visit arrived.
    - B shows each change within 5 s with the marker intact (no reload), the selection held, and the changed cards highlighted with A's user named.
    - In a second case, B's grid stays unchanged during a drag until Escape.

## Consequences

### Amendment 2026-11-10 — PK-219

PK-219 amends "each re-read is audited": successful list reads (`read_day_book`, `search_people`) write at most one row per user, action, patient and UTC day, preserving the first `occurred_at`. The check uses `audit_event` inside the read's transaction; decision 1's single writer makes check-then-insert race-free. Detail reads, break-glass, every write and every failed or denied outcome retain their own rows. No separate audit file or snapshot cadence change is made. See [audit-growth](../design/audit-growth.md) for the measurement and the revised six-year projection of about 3.9–4.7 GB, with reads at 27–39%, unchanged under push.

The original cost illustration below is historical and superseded by this amendment.

- Every seat re-reads on every change, including changes at other offices and on other days. That is about 150 changes × 12 seats, or 1,800 re-reads a day, and a week view makes 7 reads for each. Each re-read is audited. In the worst case that is about 72,000 audit rows a day, or about 3.5 GB a year. The owner accepted both costs: "storage is cheap".
- Each change queues up to one read per seat on the store thread. Query and queue cost must be measured on a full office day.
- **The version allows caching, and caching is the first lever if that measurement shows re-read cost matters.** The server may cache the assembled day-book projection keyed by office, date, version and the office's local today.
  - The key needs today because `allowed_actions` changes at midnight without a write.
  - A cached entry can never outlive a change, because the version is bumped in the store loop after the outermost commit and before the next job.
  - Each request still runs its own access check, its own undo offer for the reader, and its own audit check, subject to the PK-219 list-read rule. The Privacy view stays in the client.
  - This is an explicit exception to the implementer rule "Database is the source of truth: no caches" (`.claude/agents/claude-implementer.md`). It is valid only because the key includes the version.
  - Following the simplest-option rule, the first implementation does not build the cache. ETag and 304 responses are not used, because each read still requires the PK-219 audit check.
- A user who can see only one office still learns when something changed at another. The signal carries no data.
- Each browser holds one of its six connections to the server for the stream, or one per tab without Web Locks.
- Antivirus that filters HTTP can hold back a streamed response. A field test on a Windows office PC must confirm SSE works there. WebSocket is the fallback, used only if that test shows it is needed.

## Alternatives considered

- **Precise signals for each office and date.** TEMP triggers on every table the day book reads would record the affected office and date at write time. A drain after each job would bump versions per office and send only the days that changed. A dependency inventory, a completeness test using SQLite's authorizer, and an unhealthy-capture mode would keep it correct. Codex reviewed this design in three rounds. The owner rejected it for its complexity. It is the upgrade path if re-read volume ever measures as a problem.
- **`total_changes()` as the signal.** Reads can write audit rows, so it could signal on reads. Rejected (decision 2).
- **WebSocket or long-poll.** WebSocket needs its own reconnect, heartbeat and expiry messages. Long-poll adds a request per change. Rejected.
- **Pushing deltas.** The stream would need per-user filtering and a second projection. Rejected.
- **A second writable admin connection.** It needs `PRAGMA data_version` detection and `IMMEDIATE` transactions on both sides. Rejected by the owner.

## Review

Codex reviewed the precise design in three rounds on 2026-11-09. Each round returned CHANGES_REQUIRED, and the findings were applied. The owner then answered its open questions and chose a single writer. After those reviews, on the owner's direction (2026-11-09), the design was simplified to one server-wide change signal. A short Codex check of the simplified version found one major issue. A command inside an enclosing transaction can succeed and then be rolled back, so the signal now counts only outermost commits. That fix was applied.
