# Design: Chairside sidekick tablet

- Status: Proposed, 2026-12-05 (Revised after Fable review — Round 7)
- Relates to: [4-digit PIN sign-in](quick-pin-sign-in.md), [Voice perio and dictation](voice-perio-and-dictation.md), [Chart usability](chart-usability.md), [Perio charting](perio-charting.md), [Perio phase 2](perio-phase2.md), [ADR 0001](../adr/0001-frontend-architecture.md), [ADR 0009](../adr/0009-day-book-live-updates.md), [ADR 0011](../adr/0011-lan-tls.md), [Design system](../../DESIGN.md), [Product](../../PRODUCT.md)

Prakari's Quick Line (`ui/src/lib/chart/QuickLine.svelte`) is fast on a keyboard, but clinicians at the chair wear wet nitrile gloves and touch plastic barrier-wrapped glass. Cramming touch controls onto the primary operatory monitor steals space from the odontogram and summary rail, while OS virtual keyboards cover half the screen.

This design adds a **Sidekick Tablet** mode: a dedicated 10–15" landscape Wi-Fi tablet resting on the chairside delivery tray, paired 1:1 with the larger operatory monitor. The wall monitor stays pure **"The Quiet Console"** ([DESIGN.md](../../DESIGN.md)); the flat, barrier-wrapped tablet becomes a dedicated gloved touch deck.

> **Scope gate:** Sidekick tablet workflows have no rows in `docs/behavior/scenario-map.tsv` yet, `DESIGN.md` does not yet define a touch spacing/target scale, and the station SSE stream below requires an amendment to [ADR 0009](../adr/0009-day-book-live-updates.md). All three require owner sign-off before implementation starts.

---

## Hardware, Browser Engine & Ergonomic Scope

- **Supported browser engines:** Per [PRODUCT.md](../../PRODUCT.md) and [ADR 0001](../adr/0001-frontend-architecture.md), Prakari targets **Chromium (Chrome / Edge)** and all automated browser tests run on Chromium. **v1 therefore officially supports Android and Windows tablets running Chrome or Edge** (fullscreen PWA). **iPadOS Safari (WebKit)** is explicitly deferred to a follow-up milestone that adds a WebKit browser-test lane and validates iOS standalone-PWA cookie/storage isolation and Wake Lock behavior.
- **Paired-only in v1:** The Sidekick Tablet always operates paired with a larger primary monitor in the same `chair` operatory (`station_role = sidekick`, `station_kind = operatory`; see [4-digit PIN sign-in](quick-pin-sign-in.md)). Because the wall monitor displays the full odontogram, perio graph, and radiographs, the tablet dedicates 100% of its surface to gloved controls and safety readouts.
- **Who the Perio touch deck serves:** A solo hygienist probing 192 sites has both hands occupied (mirror + probe) — **headset voice / foot pedal** ([voice-perio-and-dictation.md](voice-perio-and-dictation.md)) serves solo probing. The Sidekick's Perio deck primarily serves **assistant-driven perio charting**, **quick band fills / corrections**, and the **one-tap gloved voice mute/pause safety control**.
- **Glove & barrier ergonomics:**
  - **Tap-only:** Zero drags, zero hover states, zero long-presses, zero right-clicks, and zero OS virtual keyboard popups (`inputmode="none"`).
  - **Audible tap confirmation:** Missed or doubled taps through wet barrier film cause the same drift as misheard voice digits — play a crisp optional audible click per accepted reading/command (plus a distinct low tone on refusal).
  - **Glare-proof active states:** High-contrast Console Cobalt borders/fills and a bold live preview bar readable under overhead operatory lights.

---

## Measured Pixel Budget (Minimum Target: `1024 × 748` CSS px)

To avoid overflow on 10–11" landscape tablets (e.g., `1024 × 768` / `1080 × 810` / `1180 × 820` CSS px), all layouts are budgeted strictly against **`1024 × 748` CSS px** with zero page scrolling:

- **Horizontal (`1024 px`):**
  - Outer padding: `12 px` left + `12 px` right = `24 px`
  - Dominant-hand side rail: `96 px` wide + `12 px` gap = `108 px`
  - **Main deck width: `892 px`**
  - **Tooth selector (16 anatomical columns across `892 px`):** `16` tiles × `51 px` wide + `14 × 4 px` intra-quadrant gaps + `12 px` midline divider = **`884 px ≤ 892 px`** (scaling smoothly up to `60–68 px` tiles on 12–15" tablets).
- **Vertical (`748 px`):**
  - Top identity & status bar: `52 px`
  - Tooth selector strip (`32 px` mode row + `2 × 48 px` tooth rows + `12 px` gaps): `140 px`
  - Main 3-column workspace (`State` + `Concepts` + `5-Surface Rosette`): `444 px`
  - Bottom live-preview & Record bar: `64 px`
  - Vertical gaps & outer padding: `48 px`
  - **Total: `748 px`** (zero scroll at minimum target).

*(A touch-scale section in `DESIGN.md` will formalize these dimensions before UI slicing begins, following `perio-charting.md`'s measured-budget rule.)*

---

## Persistent Frame (Every Screen)

- **Top Identity & Status Bar (`52 px`):**
  - **Left:** `Op 3 · Seated` · **Patient Name & Age** (fetched directly by the tablet via its own audited `GET`, never relayed over SSE) · **Alert Brick pills** (allergies, premeds, anticoagulants).
  - **Center-Right:** **`Exam Ready`** button (Phase 2) · Sync pill (`● Synced` or `Sync paused`).
  - **Far Right:** Active clinician pill (`Dr. Chen ⇄` — Phase 1: tablet-local Name + PIN sign-in/switch; Phase 2: paired dual-screen swap enforcing one user per operatory) · **`Lock`** (Phase 1: locks tablet session cleanly; Phase 2: unified dual-screen room lock with [quick-pin-sign-in.md](quick-pin-sign-in.md) Phase 3).
- **Dominant-Hand Side Rail (`96 px` wide, 1-tap `Flip L ⇄ R` for left-handed operatories):**
  - **Phase 1 rail:** **`Chart`**, **`Perio`**, **`Flip L ⇄ R`**, **`Audio`**.
  - **Phase 2 rail additions:** **`Images`** (radiograph remote), **`Patient View`** (hides staff/financial chrome on the wall monitor).
  - **Phase 3 rail additions:** **`History`** and read-only **`Schedule`** (always using Privacy initials/times so seated patients never see other patients' full names).

---

## Phase 1 View Decks (Chart & Perio)

All Chart and Perio writes compile to the exact same `quickLine.ts` / `CoreCommand` payloads as the desktop Quick Line and `ui/src/lib/menu/chart.ts`, echoing the server's `(boot, room_epoch)` on every write and stamping `input_source: "touch"` on perio entries ([voice-perio-and-dictation.md](voice-perio-and-dictation.md)).

### 1. Chart Deck (Odontogram Mode)

```text
┌────────────────────────────────────────────────────────────────────────────┬────────┐
│ Op 3 · Seated │ Marisol Vega (42) [● Penicillin]     ● Synced [Dr. Chen ⇄]🔒│[CHART] │
├────────────────────────────────────────────────────────────────────────────┼────────┤
│ TEETH: [Range] [Multi] [UR][UL][LL][LR][Upper][Lower]                      ├────────┤
│ [1][2][3][4][5][6][7][8]  [9][10][11][12][13][14][15][16]     (51×48 px)  │ Perio  │
│ [32][31][30][29][28][27][26][25]  [24][23][22][21][20][19][18][17]         ├────────┤
├─────────────┬───────────────────────────────────────┬──────────────────────┤        │
│ STATE       │ CONCEPT (fixed registry order)        │ SURFACES (#2)        │        │
│ ┌─────────┐ │ ┌─────────┐ ┌─────────┐ ┌─────────┐   │       ┌──────┐       │        │
│ │  Plan   │ │ │ Caries  │ │Defective│ │Fracture │   │       │  B   │       │        │
│ ├─────────┤ │ └─────────┘ └─────────┘ └─────────┘   │ ┌───┐ ├──────┤ ┌───┐ │        │
│ │  Done   │ │ ┌─────────┐ ┌─────────┐ ┌─────────┐   │ │ M │ │  O   │ │ D │ │        │
│ ├─────────┤ │ │Impacted │ │Unerupted│ │PA Lesion│   │ └───┘ ├──────┤ └───┘ │        │
│ │Existing │ │ └─────────┘ └─────────┘ └─────────┘   │       │  L   │       │        │
│ ├─────────┤ │                                       │       └──────┘       │  Flip  │
│ │[Conditn]│ │ MATERIAL / ALLOY (when applicable):   │ [Stamp Mode: OFF]    │ L ⇄ R  │
│ ├─────────┤ │ [PFM][Porcelain][Gold] · [HN][N][B]   │                      │        │
│ │ Missing │ │                                       │ [#2 Entries (2) ▾]   │ Audio  │
├─────────────┴───────────────────────────────────────┴──────────────────────┤        │
│ Preview: Condition · #2 MOD Caries    [Undo] [Repeat .]  [ RECORD (Cobalt)]│        │
└────────────────────────────────────────────────────────────────────────────┴────────┘
```

- **Tooth selection without `Shift+click`:** **`Range`** taps start then end tooth (e.g., `#20` → `#22` for a bridge); **`Multi`** toggles individual teeth; **`UR/UL/LL/LR/Upper/Lower`** targets quadrant/arch procedures. Missing teeth are visually ghosted; primary teeth follow the chart's existing primary toggle.
- **Fixed concept grid (registry order):** Populated directly from `ui/src/lib/menu/chart.ts` filtered by active State — no per-practice configuration table in v1.
- **Oversized 5-Surface Rosette (`180×180 px`):** Separates tooth picking from surface picking; auto-labels `I` vs. `O` and `F` vs. `B` for anterior vs. posterior teeth.
- **Stamp Mode (`Lock & Tap Teeth`):** Locks State + Concept (+ Material) for fast intake charting of multiple existing restorations or missing teeth.
- **Deletion without right-click:** **`#N Entries`** opens that tooth's entries with **`Undo`** (when `undoable_by_reader`) or **`Entered in error`** using 4 fixed preset reason chips (`Wrong tooth`, `Wrong surface`, `Duplicate`, `Wrong visit`). Free-text custom reasons remain on the primary keyboard workstation.
- **Confirmation arming:** Actions requiring confirmation on the Quick Line turn the cobalt **`RECORD`** button into **`Tap again to confirm: ...`**.

### 2. Perio Deck (Assistant Probing, Band Fills & Voice Companion)

```text
┌────────────────────────────────────────────────────────────────────────────┬────────┐
│ Op 3 · Seated │ Marisol Vega (42) [● Penicillin]     ● Synced [Sarah RDH ⇄]│ Chart  │
├────────────────────────────────────────────────────────────────────────────┼────────┤
│ TARGET: #14 DB · DEPTH →  │ #14 B:[3][2][3] L:[ ][ ][ ] │ [🎤 Voice: LIVE] ├────────┤
│ Jump tooth: [1..16] / [17..32] (missing/absent teeth ghosted)              │[PERIO] │
├───────────────────┬─────────────────────────────────┬──────────────────────┼────────┤
│ MODE & PATH       │         DEPTH / REC (mm)        │ SITE FLAGS (last)    │        │
│ [ Probe ] [ Band ]│   ┌──────┐  ┌──────┐  ┌──────┐  │ ┌──────────────────┐ │        │
│                   │   │  1   │  │  2   │  │  3   │  │ │   ● Bleeding     │ │        │
│ Step:             │   ├──────┤  ├──────┤  ├──────┤  │ ├──────────────────┤ │        │
│ [Depth] [Alt D+R] │   │  4   │  │  5   │  │  6   │  │ │   ○ Suppuration  │ │        │
│                   │   ├──────┤  ├──────┤  ├──────┤  │ ├──────────────────┤ │        │
│ Nav:              │   │  7   │  │  8   │  │  9   │  │ │   MG Defect      │ │        │
│ [← Back] [ Skip ] │   ├──────┤  ├──────┤  ├──────┤  │ └──────────────────┘ │  Flip  │
│ [ Flip Dir ← / → ]│   │  <3  │  │  0   │  │ 10+  │  │ TOOTH (#14):         │ L ⇄ R  │
│                   │   └──────┘  └──────┘  └──────┘  │ Mob:  [0][1][2][3]   │        │
│ Band Quick-Fill:  │ (recession step: [− Overgrowth])│ Furc: [0][1][2][3]   │ Audio  │
│ [Fill B] [Fill L] │                                 │ [Stage/Grade] [Undo] │        │
└───────────────────┴─────────────────────────────────┴──────────────────────┴────────┘
```

- **Single probe queue ownership & user-attribution alignment:**
  - **Phase 1 (HTTP-only explicit entries, independent screen sessions):** No intent relay exists yet. The Sidekick Perio deck writes explicit **tooth/site and band** entries (`1-8 b 2`, `#14 b 3`, `mobility`, `furcation`, `stage/grade`, `finish`) directly via HTTP `runChartCommands` (`input_source: "touch"`, `expected_revision`, `(boot, room_epoch)`) under the Sidekick's own authenticated session — so even if two staff members are signed into the two screens, every write is attributed accurately.
  - **Phase 2 (Paired live cursor + single-user-per-operatory):** The **Primary Op PC** owns the single `probePath` / `probeQueue` cursor and FIFO buffer, and **PIN Phase 3 enforces one active user per paired operatory** (`operatory_room_state.active_user_id`). Tapping `1–9`, `<3`, `Back`, `Skip`, or `Bleeding` in Probe mode posts a **strictly ordered, acknowledged intent** (`POST /api/stations/current/intent`, rejected with `409 clinician_mismatch` if caller ≠ `active_user_id`) so every probe write executes on the primary PC's single queue under the exact same user identity.
- **`10+` key:** Temporarily flips the top row to `10 11 12 13 14 15` for one tap, then returns to `1–9`.
- **Voice Companion (Phase 3):** The **`🎤 Voice: LIVE / PAUSED`** pill calls `POST /api/stations/current/voice-pause` to toggle `operatory_room_state.voice_paused` on the server (checked both at `/api/voice/perio-utterance` and at `runChartCommands` write time; see [voice-perio-and-dictation.md](voice-perio-and-dictation.md)).

### Explicitly Deferred from Phase 1
- **`Plan` financial deck (deferred):** Accepting/declining plan items touches money (`expected_fee_cents`, and the stale-card recovery rules in `docs/pitfalls.md` PK-355 / PK-670). Keep financial plan decisions on the primary workstation until those invariants are ported cleanly; clinical **`Plan`** and **`Done`** (`plan_items` / `complete_procedure`) live on the Chart Deck.
- **`Schedule` flow writes (deferred):** `api/src/app/flow.rs` currently mints idempotency keys server-side, so a retried Wi-Fi `Seat` tap would be refused after succeeding. Flow writes wait until `flow.rs` accepts client idempotency keys.
- **`History` deck (deferred):** `Med Hx Reviewed`, `Premed Taken`, and `Record Vitals` follow in Phase 3 once Chart and Perio decks are proven.
- **`Images` remote & `Patient View` (Phase 2):** Pairing intents over `POST /api/stations/current/intent` + station SSE to step/zoom radiographs on the wall monitor and toggle `Patient View`.

---

## Intra-Office `Exam Ready` Signal (Phase 2)

`Exam Ready` is modeled as a **real, typed appointment lifecycle event / command** — never ephemeral server memory — so it gets full auditability, day-book visibility, and accurate exam-wait time tracking for free:

- **Commands:** `request_exam { appointment_id, target_provider_id? }`, `acknowledge_exam_request { appointment_id }`, `clear_exam_request { appointment_id, reason }` (typed signal kind so a second chairside signal can be added later without schema churn).
- **UI:**
  - Tapping **`Exam Ready`** in Op 3 turns the pill **Caution Amber** (`Exam ready · 3m`) — following [DESIGN.md](../../DESIGN.md) color semantics (Caution Amber for waiting, never Now Red or Alert Brick).
  - On the target doctor's active station (or all active doctors if unassigned), a quiet Caution Amber pill appears: **`Op 3 · Exam ready (3m)`**. Tapping it offers **`On my way`** (`acknowledge_exam_request`), updating Op 3's pill to `Dr. Chen on the way`.
- **Clear conditions:** Automatically clears on **(a)** doctor PIN arrival in that operatory, **(b)** appointment `check_out`, **(c)** explicit cancellation/acknowledgement completion, or **(d)** end of the office's **building day** (timeout).

---

## Server-Owned Room State, Station SSE (ADR 0009 Amendment) & Reliability

### 1. Unified `operatory_room_state` + `(boot, room_epoch)`
The server holds one in-memory `operatory_room_state` per enrolled `chair` operatory (no SQLite write churn on navigation), paired with the server's `boot` ULID from [ADR 0009](../adr/0009-day-book-live-updates.md) decision 7 so a server restart cleanly invalidates every stale epoch:

```text
operatory_room_state {
  operatory_id,
  boot,                   // server boot ULID
  room_epoch,             // bumps ONLY on patient/chart rebinding or clinician swap
  chart_version,          // bumps whenever a committed command writes to bound_chart_id (triggers peer re-read)
  last_activity_at,       // server timestamp of latest unlocked client input/write in this operatory (15m room idle clock)
  ui_seq,                 // bumps on view / selection / cursor / patient_view updates (never invalidates writes)
  expected_intent_seq,    // next intent_seq expected for (boot, room_epoch) — enables clean reload resync
  bound_patient_id,       // NULL when on Room Ready / Schedule
  bound_chart_id,         // NULL when on Room Ready / Schedule
  active_user_id,         // NULL in Phase 1 (and when 0 live room sessions remain); enforced single user in Phase 2+
  active_view,            // "room_ready" | "schedule" | "chart" | "perio" | "images"
  selected_teeth,
  probe_cursor,
  voice_paused,           // server-enforced gate for /api/voice/perio-utterance and voice runChartCommands
  patient_view,
}
```

- **Why `room_epoch` does NOT bump on view changes:** Switching the wall monitor between Chart and Perio bumps `ui_seq`, not `room_epoch`, so an in-flight tablet write or voice utterance on the same patient is never spuriously refused. `room_epoch` bumps **only** when `bound_patient_id` / `bound_chart_id` changes (including unbinding to Schedule/Room Ready) or when a clinician swap commits.
- **Peer chart re-read & shared 15-minute operatory idle/wake clock (Owner Decision 2026-12-05):**
  - Whenever any committed command mutates `bound_chart_id` inside the store job, the server increments `chart_version` and broadcasts the updated unlocked snapshot over `GET /api/stations/current/events`. A paired screen whose peer updated the chart re-reads via normal audited HTTP `GET`s (`Prakari-Background: 1` for external/front-desk writes).
  - **Shared room activity (`idleWatcher.resetUntil(deadlineMs)` from Sidekick Phase 1 onward):** `ui/src/lib/idle.ts` gains `idleWatcher.resetUntil(deadlineMs)` (a no-op while paused/locked, taking `max(currentDeadline, deadlineMs)` so a stale heartbeat never shortens a peer's newer local activity). Any input on **any unlocked client in the operatory** — local pointer/keyboard/tap activity via `POST /api/stations/current/activity` (requires enrolled device cookie + unlocked session with `session.station_id == cookie.station_id`, returning `401 session_locked` when locked and `401 unauthenticated` when signed out/expired, no body; leading-edge throttle `min(60 s, timeout / 4)`), committed operatory writes (Chart Deck, Perio Deck, committed voice perio readings), or applied Phase 2 intents — updates `operatory_room_state.last_activity_at` and emits `room_activity { last_activity_at, source_station_id }` to unlocked peers in that same `operatory_id`.
  - **Deadline arming & Wake Lock lifecycle:** Peers arm their idle timer **only** on `room_activity` (never on SSE snapshots or `chart_version` bumps), ignoring any `last_activity_at <= last_applied_activity_at`, computing `remainingMs = (last_activity_at + timeoutMs) - serverNow().getTime()` (`ui/src/lib/time.ts`), locking immediately if `remainingMs <= 0`, and otherwise calling `idleWatcher.resetUntil(Date.now() + remainingMs)` plus refreshing server `last_seen` (foreground chart re-read or throttled foreground `GET /api/session` touch at most once per 5 min). On the Sidekick Tablet, Screen Wake Lock is acquired when unlocking into an active operatory session (and re-acquired on `visibilitychange` while unlocked) and **released immediately on `Lock`, `signed_out`, or tab hide**. Passive SSE `ping` events (`Sessions::peek_user`), reconnect snapshots, and external writes from outside the operatory never update `last_activity_at`. After `operatory_idle_lock_minutes` (default **15 minutes**) with no input on *any* client in the operatory, all unlocked clients in that operatory call `lock_session` ([quick-pin-sign-in.md](quick-pin-sign-in.md)).
- **Atomic write check:** Every Sidekick write (and enrolled-operatory primary-PC / voice perio write) echoes `{ boot, room_epoch }`. The server verifies `(boot, room_epoch)` and `bound_chart_id` **inside the same store job** as the command, before running it — returning `409 room_context_changed` if stale.
- **How the Primary Op PC updates state:** When the Primary Op PC binds/unbinds a patient or changes view/selection/cursor, it posts `POST /api/stations/current/state` (station derived strictly from its enrolled device cookie). Whenever `bound_chart_id` becomes `NULL`, the Sidekick disables its write decks automatically until a chart is bound again.

### 2. Station SSE Endpoint (Proposed Amendment to ADR 0009)
[ADR 0009](../adr/0009-day-book-live-updates.md) currently scopes `GET /api/changes` to a signal-only day-book stream (decisions 3 and 13). Rather than overloading `GET /api/changes`, this design proposes an **ADR 0009 amendment** adding a dedicated, operatory-scoped stream:
- **Endpoint:** `GET /api/stations/current/events` (station and `operatory_id` derived strictly from the enrolled device cookie — never a URL param).
- **Two connection modes (supports start-of-day / expired-lock paired swaps):**
  1. **Control-only mode (device cookie only — signed out, locked, or after 30-min lock expiry / restart):** Requires a valid, unrevoked enrolled station device cookie (re-checked on every 25 s `event: ping`; ends with `station_revoked` on revocation). Emits **only** zero-PHI control events: `{ locked: true, signed_out: bool, station_label }`, `swap_prepare`, `swap_ready`, and `unlocked`. Zero `chart_id`, view, or cursor pointers are ever sent in control-only mode.
  2. **Unlocked mode (device cookie + unlocked session):** Checks the authenticated session **and `chart.view`** at connect/unlock and on every 25 s `event: ping` (ending with `signed_out` or `forbidden` on revocation, mirroring ADR 0009 decision 5). Uses `Sessions::peek_user` (`api/src/session.rs`) so passive SSE pings **never extend session idle time** (ADR 0009 decision 6).
- **No PHI in station SSE:** Unlocked snapshots carry pointers and transient UI state (`boot`, `room_epoch`, `chart_version`, `last_activity_at`, `ui_seq`, `expected_intent_seq`, `chart_id`, `active_view`, `selected_teeth`, `probe_cursor`, `voice_paused`, `patient_view`) plus `room_activity` heartbeats — never `patient_name`, DOB, medical alerts, diagnoses, or stored clinical records. Whenever `chart_id` or `chart_version` advances, each paired screen reads patient/chart data via normal permission-checked, audited HTTP `GET`s under its own session. *(The proposed ADR 0009 amendment explicitly covers both this operatory-scoped `chart_version` re-read signal and the deliberate ADR 0009 decision 6 exception allowing throttled foreground `GET /api/session` / re-read touches triggered by same-operatory `room_activity`.)*

### 3. Strictly Ordered, Acknowledged Pairing Intents (Phase 2 — Zero Drift)
Because SSE reconnects (1–30 s backoff) replay only the latest UI snapshot, raw fire-and-forget probe taps would drop or duplicate digits on Wi-Fi hiccups. All Sidekick → Primary PC intents (`POST /api/stations/current/intent`, station derived from device cookie) enforce strict sequential delivery:
- **Client serialization & reload resync:** The Sidekick sends **at most one `POST /api/stations/current/intent` in flight at a time** (FIFO client queue), assigning `intent_seq = last_sent_seq + 1` per `(boot, room_epoch)` with a fresh `intent_id` (ULID). On initial load or mid-exam reload, the Sidekick initializes its next `intent_seq` from `expected_intent_seq` in the unlocked SSE snapshot (so a reload never restarts at `1` mid-exam).
- **Server strict-sequence & user check:** The server verifies `caller.user_id == operatory_room_state.active_user_id` (`409 clinician_mismatch` otherwise), verifies `(boot, room_epoch)`, and accepts **only `intent_seq == expected_intent_seq`**:
  - Repeated `intent_id` with the matching `intent_seq` returns `200` idempotently.
  - Any gap or out-of-order `intent_seq` is refused with **`409 intent_sequence_gap { expected_intent_seq }`** (never silently dropping a digit; if the Sidekick's local queue is empty after a reload, it adopts `expected_intent_seq` and retries cleanly).
- **Bounded ring buffer & overflow refusal:** Unacknowledged intents are buffered in memory per `operatory_id` up to a fixed cap (**64 intents**, cleared whenever `room_epoch` bumps). If the buffer is full (Primary Display stopped acknowledging), the server refuses new intents with **`409 intent_buffer_full`** rather than evicting unapplied digits, and the Sidekick pauses probe input with a clear notice (`"Op 3 Display is not responding; wait or chart on the main screen."`).
- **Replay & ack:** On SSE reconnect, the server replays every unacknowledged intent with `intent_seq > last_ack_seq` in strict order; the Primary Op PC deduplicates by `intent_id`, applies each in order to its single queue, and acknowledges via `POST /api/stations/current/intent/ack { boot, room_epoch, up_to_seq }`.
- *(Note: Phase 2 `probe_input` intents carry transient keypress-equivalent inputs like `digit: 3` or `flag: bleeding`, never PHI or stored patient records; every resulting clinical write still goes through audited `runChartCommands` on the Primary PC with `input_source: "touch"`.)*

### 4. Clean Channel Separation & ADR 0011 Offline Fallback
- **HTTP writes are independent of SSE liveness:** Do not disable **`RECORD`** merely because SSE is briefly reconnecting. Show **`Sync paused`** and rely on `(boot, room_epoch)` verification + client idempotency keys on HTTP `POST`.
- **LAN TLS & offline fallback ([ADR 0011](../adr/0011-lan-tls.md)):** Prakari serves LAN HTTPS via `<label>.lan.<domain>` with a Let's Encrypt cert (no private CA). If an internet outage forces seats onto plain HTTP (`prakari.local`), the Sidekick loses its HTTPS-origin device cookie, PWA install context, and Wake Lock — staff fall back to the primary operatory PC's keyboard/mouse until HTTPS resolves. Offices wanting uninterrupted Sidekick operation during internet outages should configure a local DNS record for `<label>.lan.<domain>` on the office router so HTTPS remains valid locally until certificate expiry.

---

## Phased Rollout (Aligned Across All Three Docs)

1. **Phase 0 — Prerequisites:** Implement [ADR 0009](../adr/0009-day-book-live-updates.md) (`GET /api/changes`), ratify the ADR 0009 amendment for `GET /api/stations/current/events`, add the touch-scale section to `DESIGN.md`, and complete **PIN Phase 1 + PIN Phase 2** ([quick-pin-sign-in.md](quick-pin-sign-in.md) — station enrollment, `operatory_room_state`, and fresh scoped PIN sign-in so the keyboard-free tablet has a real sign-in path on day one).
2. **Phase 1 — Sidekick Chart & Explicit-Site Perio Decks (HTTP + `(boot, room_epoch)`):** Ship `/pad` PWA for Chromium tablets, pointers-only `GET /api/stations/current/events`, shared 15-minute operatory idle/wake sync (`POST /api/stations/current/activity`, `last_activity_at`, `idleWatcher.resetUntil(deadlineMs)`, Wake Lock lifecycle), Chart Deck, explicit-site/band Perio Deck (`input_source: "touch"`) with audible tap clicks, and independent tablet-local Lock/PIN sign-in (no intent relay yet).
3. **Phase 2 — Sequenced Pairing Intents, Paired Swap & `Exam Ready`:** Enforce single-user-per-operatory + two-phase paired clinician swap + unified dual-screen `Lock` (**PIN Phase 3**), add strictly ordered `POST /api/stations/current/intent` + `/ack` (primary-PC-owned live Perio Probe cursor, `Images` remote, `Patient View`), and add the `Exam Ready` appointment event.
4. **Phase 3 — Expanded Views, Voice Companion & iPadOS WebKit:** Add `History` deck, client-idempotent `Schedule` flow actions (with Privacy mode), server-enforced Voice Perio mute toggle (**Voice Phase 3**), and a dedicated WebKit browser-test lane to formally support iPadOS Safari.

---

## Open Questions

1. **ADR 0009 amendment:** Confirm adding `GET /api/stations/current/events` as a separate operatory-scoped SSE endpoint with control-only (device-cookie) and unlocked (`chart.view`) modes (keeping `GET /api/changes` strictly signal-only and day-book-only).
2. **`operatory_room_state` storage:** Confirm keeping `operatory_room_state` in memory paired with `boot` (zero SQLite write churn; server restart safely forces re-bind via `boot` mismatch) rather than persisting navigation state to SQLite.
3. **Touch target floor on `1024 px` tablets:** At `1024 px` landscape, 16 anatomical tooth tiles are `51 × 48 px` with `4 px` gaps (widening to `60+ px` on 12–15" tablets). Should `DESIGN.md` set `48 px` as the minimum touch-tile floor for dense anatomical strips (while keeping primary action buttons at `56–64 px`), or use an Upper/Lower arch toggle on `<1150 px` screens so every tooth tile stays `≥64 px`?
4. **`Exam Ready` permission:** Gate `request_exam` on `chart.record` (so hygienists and EFDAs can request an exam without holding `schedule.flow`), with `schedule.view` sufficient to display the badge on the Day Book?
