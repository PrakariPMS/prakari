# Design: 4-digit PIN sign-in and station context

- Status: Proposed, 2026-12-05 (Revised after Fable review — Round 7)
- Relates to: [Permissions](permissions.md), [Chairside sidekick tablet](sidekick-tablet.md), [Voice perio and dictation](voice-perio-and-dictation.md), [ADR 0009](../adr/0009-day-book-live-updates.md), [ADR 0011](../adr/0011-lan-tls.md), [ADR 0015](../adr/0015-second-factor-and-session-record.md), [Product](../../PRODUCT.md), [Context](../../CONTEXT.md)

Clinicians in a dental office move between operatories all day while wearing exam gloves. Typing a full username and password every time a workstation idle-locks or a doctor steps into a hygiene room tempts offices into sharing a single logged-in account — undermining audit attribution and permission boundaries.

This design adds **local-by-default station enrollment**, **name-tile + 4-digit PIN re-authentication**, **scoped operatory PIN sessions**, and **room-context rules** that keep every operatory bound to the right patient.

> **Scope gate:** PIN sign-in and station enrollment have no rows in `docs/behavior/scenario-map.tsv` yet. Before implementation starts, add scenario rows and confirm owner approval on the authentication policy below.

---

## Core Decisions

1. **Local workstation by default, HTTPS required.** Setting up any workstation or tablet defaults to **local (office LAN)**, aligned with Prakari's existing `office_network` boundary ([ADR 0015](../adr/0015-second-factor-and-session-record.md) decision 2; `api/src/app/sign_in.rs`). Enrollment and all PIN endpoints **refuse non-HTTPS origins** (except loopback `localhost` for dev/tests) and issue `HttpOnly; Secure; SameSite=Strict` cookies.
2. **Name tile + 4-digit PIN (not PIN-only).** Clinicians tap their large gloved name tile and enter their 4-digit PIN (5 taps total). *(See Alternatives Considered for why PIN-only was rejected.)*
3. **PIN is same-day re-authentication, not first-factor sign-in.** Every user must complete one full password sign-in per **building day** on an enrolled station at that office (`user_session.office_id` derived from the station device cookie; a password sign-in on an unenrolled browser has `office_id = NULL` and does not satisfy the office daily password check). For the rest of that building day, their 4-digit PIN unlocks or signs in on any enrolled local station at that office.
4. **Separate PIN failure counter (never locks passwords).** 5 consecutive wrong PIN attempts for a user **disables PIN for that user until their next successful password sign-in or password unlock** — never touching the password lockout counter in `src/credentials.rs` and leaving zero cumulative per-day guessing loophole.
5. **Deny-by-default operatory PIN scope from Phase 1.** Because a patient sits at arm's length in an operatory and can observe a 4-digit PIN being tapped, **every PIN unlock or PIN sign-in on an `operatory` station runs with effective `pin_scope = 'operatory_room'`** — a deny-by-default allow-list restricted to clinical work on that operatory's server-bound patient (plus read-only day book / room binding). Everything else requires a password step-up.
6. **Station context beats cross-room memory.** An operatory never pulls in a patient from another room on sign-in, and never auto-reads an unrequested patient chart.

---

## Station Model & Enrollment

Every enrolled local browser seat (desktop PC, Electron shell, or Wi-Fi sidekick tablet) is registered as a **Station**:

| Column | Meaning |
|---|---|
| `station_id` | ULID |
| `office_id` | Office building the station belongs to (FK + index) |
| `label` | Human name, e.g. `"Op 3 Display"`, `"Op 3 Sidekick"`, `"Front Desk 1"`, `"Dr. Chen Office"` |
| `station_kind` | `operatory` or `non_op` (front desk, private office, sterilization/lab) |
| `station_role` | `primary` (full Prakari UI) or `sidekick` (paired chairside touch deck; valid only when `station_kind = operatory`) |
| `operatory_id` | Required when `station_kind = operatory` (FK + index); **restricted to `operatory.kind = 'chair'`** (rejects `note_lane`); `NULL` when `non_op` |
| `device_token_hash` | SHA-256 hash of the long-lived device cookie token |
| `enrolled_by` / `enrolled_at` | Admin user + timestamp |
| `revoked_at` / `revoked_by` | `NULL` while active; revoking immediately closes all in-memory sessions bound to this station and disables PIN and pairing |

### Enrollment Flow
1. An admin (`users.manage` or `setup.office`) signs in with full password credentials on the new seat over HTTPS on `office_network`.
2. In **Setup → Stations → Enroll this device**, **Local office station** is selected by default. The admin chooses `Operatory` (selecting a `chair` operatory) or `Non-operatory`, plus `Primary display` or `Sidekick tablet`, and saves.
3. The server refuses plain-HTTP origins (outside `localhost`), issues an `HttpOnly; Secure; SameSite=Strict` device cookie bound to `station_id`, and records an `enroll_station` audit event. *(Note: `api/src/session.rs::set_cookie` gains a `secure: bool` parameter — set `true` for all HTTPS, station, and PIN cookies, while plain-HTTP `prakari.local` fallback password sign-in keeps `secure: false` so fallback login continues working.)*
4. Lost or retired devices are revoked from **Setup → Stations** (alongside active sessions in `api/src/app/sessions.rs`). `revoke_station` updates `revoked_at`, records `revoked_by`, and closes every live in-memory session associated with `station_id` (`end_reason = 'station_revoked'`, `ended_by = revoking_admin_id`).

---

## 4-Digit PIN Security Model

### Honest Threat Model
Prakari's SQLite database is unencrypted at rest ([ADR 0015](../adr/0015-second-factor-and-session-record.md) decision 5). Hashing a 4-digit PIN (10,000 possible values) with Argon2id provides **no meaningful offline brute-force protection** if someone copies the database file. We still store `pin_hash` with Argon2id (never plaintext), but the actual security controls are:
1. **Enrolled HTTPS device cookie** (`HttpOnly; Secure; SameSite=Strict`, revocable per seat)
2. **`office_network` CIDR check** (LAN only; never accepted remotely)
3. **One password sign-in per user per building day on an enrolled station at that office** (verified against `user_session.office_id` + `auth_method IN ('password', 'password_totp')`)
4. **Dedicated per-user PIN lockout** (5 consecutive wrong PINs disables PIN until the user's next successful password sign-in or password unlock — never touches password lockout, and resets only on password verification, never on a timer)
5. **Deny-by-default operatory PIN scope** (server-enforced patient binding + password step-up)

### Registration & Rules
- Any active user can set or change their own 4-digit PIN (`0000`–`9999`) from their profile after confirming their password; an admin (`users.manage`) can clear/reset a PIN (audited).
- Because the user selects their own name tile first, **PINs do not need to be globally unique** across staff — eliminating any `"PIN already taken"` oracle and removing any lookup digest.
- Reject trivial patterns at setup: repeating digits (`0000`, `1111`, …, `9999`) and 4-digit sequential runs (`0123`, `1234`, …, `6789`, `9876`, …, `3210`).
- **Clearing PIN lockout:** Either a fresh full password sign-in **or** a successful **password `unlock_session`** (`api/src/app/sign_in.rs`) resets `pin_failed_attempts = 0` and clears `pin_disabled_until_password = 0` (audited), so a user locked out of PIN on a live session does not have to sign out and discard a draft to re-enable PIN.

### Effective `pin_scope` (In-Memory Runtime Scope + Append-Only `user_session`)
Per [ADR 0015](../adr/0015-second-factor-and-session-record.md) decision 4 and the `user_session_ends_once` trigger (`schema/prakari/schema.sql:125`), `user_session` rows are **strictly append-only** (writable only once at creation and once to record `ended_at` / `end_reason`).
- The `user_session` row therefore stores **sign-in-time** fields only (`office_id`, `station_id`, `auth_method`, `initial_pin_scope`), all listed as immutable in `user_session_ends_once`.
- **Effective runtime `pin_scope`** (`'full' | 'operatory_room'`) lives on the **in-memory session entry** (`api/src/session.rs`):
  - **Password sign-in / password+TOTP sign-in:** starts at effective `'full'`.
  - **PIN unlock on a `non_op` station:** keeps effective `'full'` (no patient at arm's length).
  - **PIN unlock on an `operatory` station:** downgrades effective scope in memory to `'operatory_room'` and writes a `session_scope_downgraded` audit event (while preserving the live session and any unsaved draft per `W18-05`).
  - **Later password unlock on that same live session:** restores effective scope in memory to `'full'` and writes a `session_scope_restored` audit event.
  - **Fresh PIN sign-in / PIN swap on an `operatory` station:** starts at `initial_pin_scope = 'operatory_room'` and effective `'operatory_room'`.

### Deny-by-Default Command Allow-List for `pin_scope = 'operatory_room'`
When a session's effective scope is `'operatory_room'`, **every route and command is denied with `password_step_up_required` (403)** unless explicitly listed below (subject to the caller's normal role permissions):
1. **Session & station lifecycle:** `read_session`, `read_permissions`, `lock_session`, `unlock_session`, `sign_out`, and station `context` / `state` / `activity` / `events` (SSE) / `intent` / `voice-pause` / `swap` endpoints for the station's own `operatory_id`.
2. **Operatory day book, room binding & chair flow:** `read_day_book` (for the station's `office_id` and current building day, powering Schedule view and Room Ready), binding `operatory_room_state` to a patient currently `Seated` in or scheduled for that `operatory_id` on the current building day, and operatory-scoped `schedule.flow` commands (`mark_arrived`, `seat_patient`, `check_out` strictly for appointments assigned to this station's `operatory_id` on the current building day — enabled for Sidekick Phase 3 once `flow.rs` supports client idempotency keys).
3. **Clinical reads & writes strictly for `operatory_room_state.bound_patient_id`:**
   - Chart, odontogram, findings, completed procedures, and clinical treatment-plan item entry (`chart.view`, `chart.record`, `chart.complete`, `chart.correct_own`, `chart.correct_any`, and clinical `plan_items` under `plan.write` — covering all five states on the Sidekick Chart Deck: `Plan`, `Done`, `Existing`, `Condition`, `Missing`)
   - Perio reads, probing, staging, finish, revision, and voice perio (`POST /api/voice/perio-utterance`, `GET /api/voice/status`)
   - Clinical notes and chairside dictation (`add_note_revision`, `sign_note`, `POST /api/voice/transcribe`, `GET /api/voice/status`)
   - Medical history, allergies, premed, vitals
   - Chart documents / radiographs / images
   - `Exam Ready` appointment signal commands (`request_exam`, `acknowledge_exam_request`, `clear_exam_request`)
4. **Denied without password step-up (everything not listed above):** Prescriptions, money/ledger/receipts/claims/plan financial acceptance (`expected_fee_cents` / fee overrides), setup/users/stations/policies, global patient search (`search_people` / `search_persons`), patient registration/demographics edits, break-glass, and exports/reports.
5. **Step-up behavior:** Per-action password confirmation by default (leaves effective scope at `'operatory_room'` after the single step-up action completes). Because the Sidekick Tablet has no keyboard (`inputmode="none"`), step-up actions are performed on the primary workstation rather than the tablet.

### Unlock, Expired-Lock Re-Entry & Clinician Swap

1. **Same-user unlock while session is live (`lock_session` / `unlock_session`, preserving `W18-05` drafts):**
   - When an enrolled station idle-locks or the clinician taps **`Lock`**, the zero-PHI lock screen shows the station label (`Op 3 · Locked`) and the locked user's name pre-selected above a 72 px `0–9` keypad (plus **`Switch user`** and **`Sign in with password`**).
   - Entering their 4-digit PIN calls `unlock_session` with PIN credentials: preserves the live session and any in-progress draft or held probe readings, and sets effective `pin_scope = 'operatory_room'` if `station_kind = 'operatory'` (keeping `'full'` on `non_op`).
   - Non-operatory seats keep the practice-wide `idle_lock_minutes` setting (`DEFAULT_IDLE_LOCK_MINUTES = 10` in `src/organization.rs`, configurable `1–30` min under `security.admin`). Enrolled `chair` operatory stations use `operatory_idle_lock_minutes` (default `15`, configurable `1–30` min under `security.admin`, returned as the seat's effective `SessionPayload.idle_lock_minutes`), running locally per seat in PIN Phase 1–2 and synchronized room-wide from **Sidekick Phase 1** onward. *(Note: because `operatory_idle_lock_minutes` defaults to `15` independently, an existing office with a stricter `idle_lock_minutes` such as `5` gets 15-minute operatory rooms after upgrade until an admin adjusts `operatory_idle_lock_minutes`.)*
2. **After 30-minute locked-session expiry (e.g., returning from lunch):**
   - `api/src/session.rs` expires locked sessions after 30 minutes idle. Once expired, `unlock_session` no longer applies.
   - Punching Name tile + 4-digit PIN checks that the user completed a password sign-in on an enrolled station at this office on the current **building day**; if so, it opens a **fresh PIN session** (`auth_method = 'pin'`, `initial_pin_scope = 'operatory_room'` on ops / `'full'` on `non_op`) and loads the resolved room context. Otherwise PIN is refused with `"Sign in with your password once today before using your PIN."`
3. **Single-seat clinician swap (Phase 2):**
   - Tapping **`Switch user`** shows large gloved name tiles + the 4-digit PIN keypad (auto-submits on the 4th digit).
   - **Clean-state guard before swap:** A swap is **refused** if `probeQueue` is non-idle (unsaved/pending readings) or a note/form draft is dirty, telling the clinician to finish, save, or discard first so no queued reading, kept idempotency key, pending bleeding toggle, or undo toast can ever post under the incoming user's cookie (`docs/pitfalls.md`, PK-509/523).
   - **Hard reload + epoch bump:** Once clean, the server closes the outgoing session (`end_reason = 'swap'`), opens the incoming user's scoped PIN session, **bumps `(boot, room_epoch)` on `operatory_room_state`**, and the client performs a clean **hard reload** into the resolved room context.
4. **Forgotten swap-back protection & deadlock escape (per operatory, any unlocked operatory session):**
   - A user may hold an unlocked session (whether opened by password or PIN) in **at most one `operatory` at a time** (a paired Primary Display + Sidekick Tablet in the same operatory count together as one operatory).
   - When Dr. Chen unlocks, signs in, or swaps into **Op 4** while still unlocked in **Op 3**, the server **locks Op 3** (`lock_session` on Op 3's session(s)) rather than ending Op 3's session — so any unsaved draft or held probe queue in Op 3 is never silently discarded.
   - **Deadlock escape hatch on a locked operatory with dirty work:** If Hygienist Sarah taps **`Switch user`** on Op 3 while Dr. Chen's locked session still holds an unsaved note draft or pending probe queue, the clean-state guard refuses the normal swap, explains what is unsaved (`"Dr. Chen has an unsaved note draft on Op 3"`), and offers two buttons: **`Cancel`** (wait for Dr. Chen) or **`Discard unsaved draft & take over`** (requires a second explicit confirmation tap). Confirming the override writes a dedicated audited event (`swap_discarded_unsaved_work` naming outgoing user, incoming user, station, and unsaved item kind), discards the dirty client state, and completes the swap so the room is never deadlocked for 30 minutes.
   - **Scribing note:** An assistant charting exam findings for the doctor is routine and does *not* require swapping logins on every exam — keep "who entered the command" (the assistant's session) distinct from the visit's `provider_id`.

### Shared Operatory Idle & Wake Rule (Sidekick Phase 1 Onward — Owner Decision 2026-12-05)
Inside an enrolled `chair` operatory, all unlocked clients (Primary Display and paired Sidekick Tablet) share one **room-level activity clock** (`operatory_room_state.last_activity_at`) with a **15-minute default idle lock timeout** (`operatory_idle_lock_minutes`, configurable `1–30` min under `security.admin`):
- **Authenticated activity heartbeat (`POST /api/stations/current/activity`):** Runs through the normal unlocked-session check (returning `401 session_locked` if locked, `401 unauthenticated` if signed out or expired), requires **enrolled station device cookie + unlocked session**, verifies `session.station_id == cookie.station_id`, derives `operatory_id` strictly from the cookie, and accepts **no request body**. Unlocked operatory clients send it on local pointer/keyboard/touch activity using a **leading-edge throttle of `min(60 s, timeout / 4)`** (so even at a 1-minute timeout, heartbeats fire every 15 s). Committed clinical writes from a station in that `operatory_id` (including committed voice perio readings) and applied Phase 2 intents also update `operatory_room_state.last_activity_at`. Every update broadcasts `room_activity { last_activity_at, source_station_id }` over `GET /api/stations/current/events` to unlocked peers in that same `operatory_id`.
- **Deadline-based client & server sync (no flapping-Wi-Fi bypass, never wakes locked screens):** `ui/src/lib/idle.ts` gains **`idleWatcher.resetUntil(deadlineMs)`**, which is a **no-op while paused/locked** and only ever extends the timer (`max(currentDeadline, deadlineMs)` so a stale `room_activity` never shortens a peer's newer unsent local activity). A peer updates its deadline **only** on `room_activity` (never on SSE snapshots or `chart_version` bumps):
  - Ignore any `room_activity` with `last_activity_at <= last_applied_activity_at` (monotonic guard against reconnect replays/duplicates).
  - Compute remaining time from `serverNow().getTime()` (`ui/src/lib/time.ts`): `remainingMs = (last_activity_at + timeoutMs) - serverNow().getTime()`. If `remainingMs <= 0`, lock immediately; otherwise call `idleWatcher.resetUntil(Date.now() + remainingMs)`.
  - Refresh server session `last_seen` via a foreground chart re-read or throttled foreground `GET /api/session` touch (at most once per 5 min) so the server's 30-minute idle sweep never unexpectedly signs out an active room (explicitly documented as an ADR 0009 decision 6 exception in [sidekick-tablet.md](sidekick-tablet.md)).
- **What never extends the clock:** Passive SSE `ping` events (`Sessions::peek_user`), SSE reconnect snapshots, external writes from *outside* the operatory (e.g., front desk — whose peer chart re-reads stay `Prakari-Background: 1`), and raw/uncommitted VAD audio never update `last_activity_at`.
- **15 minutes of silence across all clients in the op → room locks:** Once `operatory_idle_lock_minutes` (default `15`) passes with no input on *any* client in that `operatory_id`, the operatory's unlocked clients call `lock_session`. *(Owner decision 2026-12-05: in Sidekick Phase 1 before Sidekick Phase 2 / PIN Phase 3 single-user-per-operatory, room-level activity intentionally keeps both operatory screens awake while staff actively work in the room; in Sidekick Phase 2 / PIN Phase 3 both screens also share `active_user_id`.)*

### Unified `Lock` & `Unlock` for Paired Stations (Phase 3)
When an operatory has a paired Primary Display and [Sidekick Tablet](sidekick-tablet.md):
- **`Lock` locks both screens together** (stopping writes on both while preserving drafts). A "Lock Pad only" mode is intentionally omitted because it would leave a live, unlocked doctor session on the wall PC's keyboard within reach of the patient. Use **`Patient View`** when keeping the chart visible for the patient.
- **Unlocking on either screen unlocks both screens together** (pushing `unlocked` over station SSE) when both hold a locked session for `active_user_id`:
  - Unlocking by **4-digit PIN** on either screen sets effective `pin_scope = 'operatory_room'` on both screens.
  - Unlocking by **password** on the Primary Display restores effective `pin_scope = 'full'` on the Primary Display while keeping the Sidekick Tablet at effective `pin_scope = 'operatory_room'` (the tablet is always PIN-scoped).

---

## Room-Context Rules (What Opens on Login / Swap)

When a user signs in or swaps onto an enrolled station, the client calls `GET /api/stations/current/context` (which checks the caller's permissions *before* any patient or appointment lookup to prevent existence leaks per [docs/pitfalls.md](../pitfalls.md)):

| Station State | What Opens | Rationale |
|---|---|---|
| **Occupied Op (1 seated visit)** *(one appointment currently `Seated` in `operatory_id` on the office's **building day**)* | **That seated patient** (binding `operatory_room_state.bound_patient_id` and preserving Chart/Perio view across a mid-visit swap, or opening Chart from a blank room). | Zero cross-room PHI leakage; hygienist and doctor swap cleanly between cleaning and exam. |
| **Occupied Op (2+ seated visits)** *(prior patient not yet checked out at front desk)* | **Explicit 2-row seated picker** naming each seated visit with a warning chip on the older visit (`Still seated — check out?`). **Never auto-picks.** Tapping a row binds `operatory_room_state`. | Front desk normally performs `check_out` at payment, so overlapping `Seated` visits happen routinely; guessing risks charting on the wrong patient. |
| **Unoccupied Op (0 seated visits)** | **Room Ready screen** showing `"Op 3 ready"` + next scheduled appointment time/initials (following Privacy view) + a single large **`Open Next Patient`** button and **`Schedule`** button. Tapping **`Open Next Patient`** binds `operatory_room_state` to that scheduled patient and opens their chart. | Never triggers an unrequested audited chart read on login, and prevents flashing Patient B's PHI while Patient A is still leaving after checkout. |
| **Non-Op Station** *(front desk, private office, lab)* | **Schedule** (today's Day Book). | Clean, predictable start with zero per-navigation DB writes; cross-station non-op resume is deferred. |

---

## Paired Operatory Swap & Single-User-Per-Operatory Rule (Phase 3)

In **Phase 3 (paired operatory mode)**, the server enforces **one active clinician per paired operatory** (`operatory_room_state.active_user_id`), eliminating any split-brain state where a Sidekick Tablet and Primary Display hold different users. Both the Primary Display and Sidekick Tablet maintain a control-only station SSE connection (`GET /api/stations/current/events`) authenticated by their enrolled device cookie **even when signed out or locked** (so swaps work cleanly at start of day, after 30-minute lock expiry, or after a server restart; see [sidekick-tablet.md](sidekick-tablet.md)).

### Non-Swap Entry & Clearing Rules (Enforcing One User Across All Auth Paths)
- **Clearing `active_user_id`:** `operatory_room_state.active_user_id` automatically clears to `NULL` whenever zero live sessions (neither Primary nor Sidekick) remain open for that `operatory_id` (via sign-out, 30-minute idle expiry sweep, `revoke_station`, or server restart).
- **Password sign-in on Primary Display** (including the mandatory daily password sign-in):
  - Runs the local clean-state check on the Primary Display; if the Primary Display is locked with another user's dirty draft or held probe queue, it presents the exact same **audited discard escape hatch** (`swap_discarded_unsaved_work` with explicit second confirmation) before proceeding.
  - Once clean (or discarded), closes any prior Sidekick session (`end_reason = 'swap'`) if a different user held `active_user_id`, sets `operatory_room_state.active_user_id` to the signing-in user, and bumps `(boot, room_epoch)` — **never blocked by an asleep or offline Sidekick Tablet**.
  - If the Sidekick Tablet was signed in as the *same* user, it stays joined (`pin_scope = 'operatory_room'`); if signed out or closed, it signs in cleanly via Name + PIN to join `active_user_id`.
- **Single-screen PIN sign-in on a paired operatory:**
  - If `active_user_id == NULL` or `target_user_id == active_user_id`, the screen joins `active_user_id` directly.
  - If `target_user_id != active_user_id`, it runs the two-phase swap protocol below — never allowing two different users to hold concurrent sessions in one paired operatory.

### Two-Phase Prepare → Confirm → Commit Protocol (Asymmetric Authority)
Because the **Primary Display owns all unsaved clinical drafts and the single probe queue** while the Sidekick Tablet holds no unsaved local drafts, peer-unreachable behavior is asymmetric:

1. **Prepare (Initiating Screen → Server):** After running its own local clean-state check (refusing or prompting the audited discard override if the initiator itself holds dirty local work), the initiator posts `POST /api/stations/current/swap/prepare { user_id, pin, discard_unsaved?: bool }`. Server verifies PIN, daily office password sign-in, and PIN lockout.
   - **Fast path (Peer has no live session on the server):** If the paired peer holds **no live session** in `api/src/session.rs` (e.g., PC asleep, browser closed, start of day, or 30-min expired), there is no peer unsaved work to protect — the server skips the SSE clean-check wait and **commits immediately**: closing the initiator's own outgoing session (`end_reason = 'swap'`) if any, opening a fresh scoped PIN session for `target_user_id`, updating `active_user_id`, bumping `(boot, room_epoch)`, and returning `Set-Cookie` directly to the initiator (if the peer happens to be open on its control-only SSE stream, it receives `swap_ready` to join or reload).
   - **Peer has a live session:** Server creates an in-memory, single-use **`pending_swap { swap_id, operatory_id, target_user_id, initiator_role, prepare_expires_at, discard_unsaved }`**. **No session has changed yet.**
2. **Clean Check (Server → Paired Peer via station SSE):** Server pushes `swap_prepare { swap_id, discard_unsaved }` over `GET /api/stations/current/events` to the paired screen.
   - **If the peer has dirty work** (Primary Display has a dirty draft or non-idle `probeQueue`) and `discard_unsaved` is false, it posts `POST /api/stations/current/swap/{swap_id}/refuse { reason, unsaved_summary }` → server cancels `pending_swap` and returns the refusal to the initiator (which offers the explicit audited discard override if the peer is locked). Neither screen switches.
   - **If clean (or `discard_unsaved` was explicitly confirmed):** the peer posts `POST /api/stations/current/swap/{swap_id}/confirm` (authenticated by its enrolled device cookie).
3. **Atomic Commit (Server):** Inside one serialized step, the server verifies `pending_swap` is unconsumed and unexpired, marks it consumed, closes any outgoing operatory sessions (`end_reason = 'swap'`), opens fresh scoped PIN sessions for `target_user_id`, updates `operatory_room_state.active_user_id` and bumps `(boot, room_epoch)`, sets a **separate claim window `claim_expires_at = committed_at + 10 s`**, and:
   - returns `Set-Cookie` (`HttpOnly; Secure; SameSite=Strict`) for the confirming peer directly in the `confirm` HTTP response (peer immediately hard-reloads);
   - pushes `swap_ready { swap_id }` over the control-only station SSE stream to the initiator **while the initiator also polls `GET /api/stations/current/swap/{swap_id}` over HTTP** (every 250 ms) so claim never depends solely on SSE delivery.
4. **Claim & Asymmetric Peer-Unreachable Handling (when Peer holds a live session):**
   - The initiator calls single-use `POST /api/stations/current/swap/{swap_id}/claim` (bound to its device cookie + `swap_id`) before `claim_expires_at` to receive its `Set-Cookie` and hard-reload. If `claim_expires_at` passes unclaimed, the server closes the unclaimed initiator session (`end_reason = 'swap_unclaimed'`).
   - **Sidekick initiates & live Primary Display is unreachable (`prepare_expires_at` = 5 s):** `pending_swap` expires cleanly with no session changes, and the Sidekick shows `"Op 3 Display is unreachable; swap from the main screen or try again."`
   - **Primary Display initiates & live Sidekick is asleep/dead/off Wi-Fi (`prepare_expires_at` = 2 s):** Because the Sidekick holds no unsaved probe queue or drafts, after 2 s with no Sidekick reply the server **commits the Primary Display swap unilaterally**, closes any stale Sidekick session (`end_reason = 'swap'`), updates `active_user_id`, bumps `(boot, room_epoch)`, and completes the Primary Display's claim immediately — so an asleep or dead tablet can **never** block clinician swaps on the wall PC.

*(Note: Before Phase 3 paired swap ships — i.e., during Sidekick Phase 1 — there is no intent relay between screens: each screen authenticates independently and posts its own direct HTTP commands under its own session cookie, so audit attribution is always exact even if two staff members use the two screens.)*

---

## ADR 0011 Offline Fallback Behavior

Per [ADR 0011](../adr/0011-lan-tls.md), if an internet outage forces seats onto the plain-HTTP `prakari.local` origin:
- Enrollment and PIN endpoints refuse plain HTTP, and `Secure` device cookies issued on `https://<label>.lan.<domain>` are not sent to `http://prakari.local`.
- Seats fall back cleanly to standard username + password sign-in (with keyboards) until HTTPS resolution returns. Offices configuring a local router DNS record for `<label>.lan.<domain>` keep HTTPS and PIN sign-in working uninterrupted throughout an internet outage until certificate expiry.

---

## Schema & Command Changes

- **`practice` table (`schema/prakari/schema.sql`):** Add `operatory_idle_lock_minutes INTEGER NOT NULL DEFAULT 15 CHECK (operatory_idle_lock_minutes BETWEEN 1 AND 30)` (mirroring `idle_lock_minutes`). Exposed via `PUT /api/practice/operatory-idle-lock` and Setup menu row `setup.operatory_idle_lock` (`security.admin`). `SessionPayload.idle_lock_minutes` returns `operatory_idle_lock_minutes` for enrolled `chair` operatory stations and `idle_lock_minutes` for all other seats; saving `setup.idle_lock` updates the local timer only on non-operatory seats, and saving `setup.operatory_idle_lock` updates it only on enrolled `chair` operatory seats.
- **`station` table:** `station_id`, `office_id` (FK + `CREATE INDEX`), `label`, `station_kind`, `station_role`, `operatory_id` (nullable FK + `CREATE INDEX`, restricted to `operatory.kind = 'chair'`), `device_token_hash`, `enrolled_by`, `enrolled_at`, `revoked_at`, `revoked_by`.
- **`user_credential` (or `user_pin`) columns:** `pin_hash` (Argon2id, nullable), `pin_updated_at`, `pin_failed_attempts` (`INTEGER NOT NULL DEFAULT 0`), `pin_disabled_until_password` (`INTEGER NOT NULL DEFAULT 0 CHECK (IN (0, 1))`).
- **`user_session` migration (`schema/prakari/schema.sql`):**
  - Add immutable sign-in-time columns: `office_id` (nullable FK + index, populated from `station.office_id` on enrolled seats, `NULL` on unenrolled seats), `station_id` (nullable FK + index), `auth_method` (`'password' | 'password_totp' | 'pin'`), and `initial_pin_scope` (`'full' | 'operatory_room'`). Migration backfill for pre-existing rows: `office_id = NULL`, `station_id = NULL`, `auth_method = CASE WHEN second_factor = 1 THEN 'password_totp' ELSE 'password' END`, `initial_pin_scope = 'full'`. Add all four to the `user_session_ends_once` trigger's immutable column checks — using **`IS NOT`** (`NEW.office_id IS NOT OLD.office_id`, `NEW.station_id IS NOT OLD.station_id`) for the nullable columns so `NULL`-to-value updates are blocked too.
  - Update `end_reason` CHECK to include `'swap'`, `'swap_unclaimed'`, and `'station_revoked'`.
  - Update `CHECK (ended_by IS NULL OR end_reason IN ('revoked', 'station_revoked'))` so `revoke_station` records the revoking admin in `ended_by`.
- **Commands:** `enroll_station`, `revoke_station`, `set_operatory_idle_lock_minutes` (mapped to `security.admin` in `src/permissions.rs` and `docs/design/permissions.md`), `set_user_pin`, `clear_user_pin`, `unlock_session_with_pin`, `sign_in_with_pin`, `swap_station_user_with_pin` — all run through the command runner with audit rows and permission checks before any lookup.

---

## Alternatives Considered

- **PIN-only entry (4 digits without tapping a name tile):** Rejected for four flaws: (1) enforcing uniqueness creates a `"PIN already taken"` oracle revealing colleagues' PINs; (2) a single gloved typo can **silently log a clinician into a colleague's session**; (3) global guessing hits *any* staff account at `staff / 9,900` per try; (4) `audit_attempt` in `src/credentials.rs` requires a `user_id`. Adding one large name tile eliminates all four issues for one extra tap.
- **Sharing the password lockout counter with PIN failures:** Rejected because a patient tapping 5 wrong PINs on a clinician's tile would lock that clinician's password sign-in office-wide, and a 15-minute rolling reset allows ~160 guesses/day against a 10,000-value PIN space.
- **Unoccupied Op auto-opening the next patient's chart on PIN login:** Rejected because opening a chart writes an audited patient read before staff requested that patient's record. A one-tap **`Open Next Patient`** button on the Room Ready screen keeps prep fast while preserving honest read auditing.
- **Cross-station non-op resume table (`user_non_op_context`):** Deferred — writing to SQLite on every navigation at non-op stations adds write churn to the single-writer store for modest benefit.

---

## Phased Rollout

1. **Phase 1 — Station Enrollment, Operatory Idle Setting & Scoped Same-User PIN Unlock:** Add `practice.operatory_idle_lock_minutes` (`DEFAULT 15`) + `set_operatory_idle_lock_minutes` (returned as effective `SessionPayload.idle_lock_minutes` for enrolled `chair` stations, running locally per seat until Sidekick Phase 1), `station` table (`operatory.kind = 'chair'`), HTTPS-only local-by-default enrollment UI, per-user PIN setup with separate failure counter (cleared on password sign-in or password unlock), immutable `user_session` columns + `user_session_ends_once` / CHECK migration, once-per-building-day enrolled-station password requirement, and Name + 4-digit PIN on `unlock_session` (preserving `W18-05` drafts and immediately enforcing in-memory `pin_scope = 'operatory_room'` deny-by-default allow-list on operatory seats).
2. **Phase 2 — Room Context, Post-Expiry PIN Sign-In & Single-Seat Swap:** Add `operatory_room_state` (shared with [sidekick-tablet.md](sidekick-tablet.md)), `GET /api/stations/current/context` (single seated / 2-row seated picker / Room Ready / Schedule), fresh scoped PIN sign-in after 30-min lock expiry (enabling keyboard-free Sidekick Phase 1 sign-in), single-seat swap (clean-state guard, `room_epoch` bump, hard reload), and per-operatory auto-lock + audited discard escape hatch on forgotten swap-back. *(Cross-client `POST /api/stations/current/activity` + `room_activity` SSE sync ship with **Sidekick Phase 1**.)*
3. **Phase 3 — Paired Operatory Swap & Unified Room Lock:** Enforce single-user-per-operatory (`operatory_room_state.active_user_id`), two-phase `prepare → confirm → commit` + 10 s claim window + HTTP poll fallback + unclaimed cleanup over the control-only station SSE stream (`GET /api/stations/current/events`), and unified dual-screen `Lock`.

---

## Open Questions

1. **Password step-up duration inside `pin_scope = 'operatory_room'`:** Confirm whether step-up stays **per single action** (proposed default — zero lingering privilege) or grants a short **5-minute** single-seat window, and confirm the deny-by-default allow-list above.
2. **Staff tiles on locked operatory screen:** Filter `Switch user` tiles to staff who have already completed their daily password sign-in on an enrolled station at this office (short list of ~5–10 tiles), or show all active clinical staff at the office with a `"Sign in with password first today"` hint for those who haven't?
