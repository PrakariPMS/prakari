# Design: Voice perio probing and clinical dictation

- Status: Proposed, 2026-12-05 (Revised after Fable review — Round 7)
- Relates to: [Perio charting](perio-charting.md), [Perio phase 2](perio-phase2.md), [Chart usability](chart-usability.md), [Chairside sidekick tablet](sidekick-tablet.md), [4-digit PIN sign-in](quick-pin-sign-in.md), [ADR 0009](../adr/0009-day-book-live-updates.md), [ADR 0011](../adr/0011-lan-tls.md), [Product](../../PRODUCT.md), [Context](../../CONTEXT.md)

Hygienists probing a 192-site perio exam have a mirror in one hand, a probe in the other, and exam gloves on both. Many offices already keep a headset connected to the primary operatory PC for voice perio. This design adds native, fully offline voice perio probing and push-to-talk clinical note dictation powered by a single local speech model on the office server PC — zero cloud audio, zero per-seat subscription, and zero WebSockets.

> **Scope gate:** `docs/design/perio-charting.md` decision 10 and `docs/behavior/scenario-map.tsv` currently mark voice scenarios `W13b-24, 26, 27, 29, 30, 35` as `out: voice input`, and hardware-probe scenarios `W13b-31, 32, 33, 34` as `out: device input`. Implementation requires an owner decision reopening `W13b-24, 26, 27, 29, 30, 35` and adding scenario rows for clinical note dictation. External electronic probe hardware (`W13b-31..34`) stays out of scope here, though this design adopts the same core safety invariants (`input_source`, monotonic ordering, idempotency, and patient-session binding) so a future device adapter shares one foundation.

---

## Product Principles & Constraints

1. **Zero audio leaves the office LAN.** Speech recognition runs locally on the office server PC. No cloud STT APIs, no internet dependency during transcription, and no third-party BAA required.
2. **Process isolation from the database writer.** C++ ONNX/native inference must **never** run in-process inside Prakari's single SQLite writer binary (`api/src/main.rs`), where a native segfault would crash the entire office's database server. Inference runs in a **supervised loopback child process (`prakari-voice`)** using the same `127.0.0.1` + mode-`0600` bearer-token pattern established for the admin channel in [ADR 0009](../adr/0009-day-book-live-updates.md) decision 1. If `prakari-voice` crashes, the supervisor restarts it cleanly without touching SQLite or open sessions.
3. **Audio and transcripts are ephemeral.** Raw PCM audio is processed in memory and discarded immediately after inference. Neither raw audio, partial hypotheses, nor transcripts are ever written to logs, SQLite, or disk (only the final clinician-approved command payload reaches the database).
4. **No WebSockets.** Audio capture is segmented client-side (by a USB HID foot pedal or lightweight VAD/silence endpointing) into short utterances sent over ordinary LAN HTTP `POST` requests. Optional Sidekick mute/pause coordination uses the station SSE endpoint (`GET /api/stations/current/events`) proposed in [sidekick-tablet.md](sidekick-tablet.md) (which requires an amendment to [ADR 0009](../adr/0009-day-book-live-updates.md)).
5. **Every clinical write stays an explicit audited command.** Voice never bypasses `record_perio_readings`, `add_note_revision`, `sign_note`, permissions (`chart.record`, `note.write`, `note.sign`), idempotency, or the exam lifecycle.
6. **Station scoping:**
   - **Voice perio probing** requires an **enrolled `chair` operatory primary station** (HTTPS + station device cookie + `operatory_room_state` + `(boot, room_epoch)` + `voice_paused`). Unenrolled seats and `non_op` stations do not offer voice perio.
   - **Push-to-talk clinical note dictation** (`POST /api/voice/transcribe`) works on **any** office-LAN HTTPS seat (`office_network` + `note.write`), enrolled or unenrolled, so clinicians can dictate notes in a private office as well as chairside.

---

## Hardware & Audio Topology

The primary operatory PC owns both the probe cursor/queue and the office's best microphone: the hygienist's close-talk headset.

```text
[Headset Mic] ──► Primary Op PC (Chrome/Edge AudioWorklet, 16 kHz mono PCM)
[Foot Pedal]  ──► (optional USB HID hold-to-talk key — recommended for v1)
                        │
                        │  Serialized utterance POST over LAN HTTPS
                        │  (/api/voice/perio-utterance or /api/voice/transcribe)
                        ▼
               Prakari Rust Server PC (axum)
                        │  Loopback HTTP + bearer token (127.0.0.1)
                        ▼
               prakari-voice (supervised child process: sherpa-onnx)
                 ├── Silero VAD (MIT, ~2 MB)
                 └── Parakeet TDT 0.6B v2 INT8 (CC-BY-4.0, ~640 MB)
                        │
                        ▼
[Headset Ear] ◄── Primary Op PC (pre-rendered audio clips routed via <audio>.setSinkId)
                        ▲
                        │  Server-enforced Pause / Resume (HTTP POST + station SSE)
                  Sidekick Tablet (optional companion on chairside tray)
```

### Why capture on the primary operatory PC
- **Acoustic quality:** A close-talk noise-canceling headset rejects suction, ultrasonic scalers, and adjacent-op handpieces far better than a barrier-wrapped tablet lying flat on a tray.
- **Browser reliability:** Desktop Chrome/Edge (or Electron) on wired LAN provides stable `AudioWorklet` capture, persistent mic permissions, and earpiece output routing (`setSinkId`) without iPadOS Safari background suspension.
- **One probe driver, one cursor:** The primary operatory PC owns the single `probePath` / `probeQueue` state machine. Even when a [Sidekick Tablet](sidekick-tablet.md) is paired, there is never a second competing probe FIFO queue.
- **Earpiece-only feedback via `<audio>.setSinkId`:** Browser `window.speechSynthesis` cannot be routed with `setSinkId` and plays over the default desktop speakers. All tones and short spoken anchors (`"Upper lingual, tooth 16"`, `"Ten"`–`"Fifteen"`, `"Paused"`) therefore use a tiny bundled set of **pre-rendered offline audio clips** played through an `<audio>` element bound to the headset's output sink — guaranteeing consistent sound across Chrome/Edge/Electron and zero patient distraction.

---

## Open-Source Local STT Stack (One Model)

To keep installation, RAM usage, and testing manageable on a single office PC, v1 ships **one** speech recognition model inside `prakari-voice` (built on **`sherpa-onnx`**, `Apache-2.0`, zero Python):

| Component | Model | License | Approx. Size | Role |
|---|---|---|---|---|
| **VAD** | **Silero VAD** | MIT | ~2 MB | Trims leading/trailing silence and gates suction/HVAC hum before inference. |
| **ASR** | **NVIDIA Parakeet TDT 0.6B v2** (English, INT8 ONNX) | CC-BY-4.0 | ~640 MB | Handles both short perio utterances (`"three two three"`) and push-to-talk clinical notes (`add_note_revision`), with native punctuation and zero Whisper silence-hallucinations. |

Model files are an optional download (`prakari-admin voice install`) stored in the office data directory; offices that do not enable voice pay zero RAM or disk overhead.

### Required Pre-Implementation Spike
CPU share, latency, confidence signals, and dental terminology accuracy on an office-grade CPU-only PC are **unvalidated until measured**. Before writing production routes, run a benchmark spike on a reference office PC verifying:
1. Single-utterance latency for 1–2 second perio triplets (`"3 4 5"`, `"12 bleeding"`) under 1, 2, and 4 concurrent operatories.
2. **Usable confidence / log-probability output from Parakeet TDT via `sherpa-onnx`** (required to implement `W13b-27` ambiguity gating cleanly; if per-token scores are unavailable in the ONNX wrapper, identify the fallback ambiguity detector before proceeding).
3. Batch latency and dental-term WER on 30–60 second clinical note samples (`periapical`, `furcation`, `chlorhexidine`, `lidocaine`, `MOD`, `PFM`, `D4910`).
4. Accuracy under recorded suction/handpiece background noise with a standard operatory headset.

---

## Pipeline 1: Voice Perio Probing

### Utterance Capture, Strict Ordering & Endpointing
Mid-word token streaming creates unavoidable prefix ambiguity (`"four"` vs. `"fourteen"`, `"six"` vs. `"sixteen"`), and concurrent in-flight POSTs risk out-of-order digit drift. Capture therefore enforces **utterance endpointing + strict serialization**:
- **Recommended trigger (v1): USB HID foot pedal (hold-to-talk)** — maps to a regular browser key, eliminating background suction triggers and patient-chatter false positives.
- **Hands-free mode (optional):** Client-side VAD endpoints each short spoken burst (e.g., `"three two three"` or `"three four five bleeding"`) after ~300 ms of trailing silence.
- **Strict in-order serialization (zero out-of-order drift):**
  - Each capture activation creates a `capture_session_id` (ULID) with a monotonic `utterance_seq` (`1, 2, 3, …`).
  - The primary PC sends **at most one `POST /api/voice/perio-utterance` in flight at a time**, holding any subsequent VAD-endpointed burst in a small local FIFO queue until the prior HTTP response returns.
  - The server validates `utterance_seq` monotonically per `capture_session_id` (rejecting stale or out-of-order replays).
  - If **any** response returns **ambiguous (`W13b-27`)**, **unsupported (`W13b-30`)**, or **refused (4xx / conflict / paused)**, the client **immediately discards all locally queued unposted bursts, stops the `MediaStreamTrack`, and pauses capture** so no trailing speech ever applies past an uncertain site.
- **Resume rule:** Once paused (by voice `"pause"`, ambiguity, refusal, patient switch, or tablet tap), **resuming requires a deliberate tap, pedal press, or key press — never a wake phrase**.
- **Mic track shutdown on pause:** Pausing stops the live `MediaStreamTrack` (not just muting frames) so patient conversation never streams to the server.

### Explicit Mapping to Existing Code (`probePath.ts` vs. Quick Line Entries)
`probeKey` in `ui/src/lib/chart/probePath.ts` currently handles only single characters (`0`–`9`, `u`, ` `, `Backspace`, `r`, `b`, `s`, `m`, `Escape`). To support `10–15 mm` depths cleanly without leaving `state.last` stale (which would mis-target a following `"bleeding"`), we add one pure transition **`probeDepth(state, mm, context)`** (`0 <= mm <= 15`) in `probePath.ts` that:
- checks `state.ended` first (returning unhandled/no-op when ended, matching `probeKey`);
- honors `state.step`: when `state.step === 'recession'` it applies `state.negative` (`mm !== 0 ? -mm : 0`, matching `atRecession`), resets `negative: false`, posts `part: 'recession'`, and advances; when `state.step === 'depth'` it posts `part: 'depth'` and calls `afterReading(state, context, state.target)` (updating `state.last`).
- **Voice v1 alternate-mode guard:** Because spoken recession is deferred to v2, Voice Perio v1 refuses to start when the clinician's `alternate` (depth+recession) preference is enabled (`"Turn off alternate recession mode to use voice probing."`). While capture is live, `view_alternate_recession` is disabled in the UI — and as defense in depth, any transition of `context.alternate` to `true` immediately pauses voice capture and stops the `MediaStreamTrack` — guaranteeing that a spoken `"3 4 5"` always records three depths in displayed site order.

Voice utterances compile through a deterministic **voice perio parser** into two explicit output shapes — both queued through the primary PC's single `probeQueue.ts` → `runChartCommands` pipeline:

#### v1 Grammar (Keep Tight for High Accuracy)

| Spoken Utterance | Parsed Target | Dispatches Via |
|---|---|---|
| Single digit or triplet (`"3"`, `"3 4 5"`) | `0–9` mm at active site(s) in displayed site order (`W13b-26`) | `probeDepth(state, mm, context)` (`ProbePost`, `part: 'depth'`) |
| Two-digit depth (`"ten"`..`"fifteen"`) | `10–15` mm at active site (never split into `1` + `0`) | `probeDepth(state, mm, context)` (`ProbePost`, `part: 'depth'`, updates `state.last` and advances) |
| `"under"` | Under-threshold mark at active site | `ProbePost` (`part: 'under'`) via `probeKey('u')` |
| `"bleeding"` / `"bleeding distal / mid / mesial / all"` | Bleeding on `state.last`, or explicitly named site(s) on `state.last.tooth` | `ProbePost` (`part: 'bleeding'`) or explicit `PerioEntry` on `state.last.tooth` |
| `"skip"` | Leave active site unmeasured (blank, never zero) and advance | `probeKey(' ')` |
| `"back"` / `"undo"` | Step back or undo last committed voice command | `probeKey('Backspace')` / `undo` command with `undone_command_id` and fixed reason `DEFAULT_VOICE_UNDO_REASON = "Undone by perio voice command"` |
| `"pause"` | Stop mic track and pause voice capture | Local capture state + server `voice_paused` |

#### v2 Grammar Additions (After v1 Proves Reliable)
- `"suppuration [distal|mid|mesial|all]"` and `"mucogingival"`
- `"recession N"` / `"overgrowth N"` (`-N` mm)
- `"tooth N [buccal|lingual]"` jump (`onprobejump`)
- `"reverse"` (`probeKey('r')`)
- `"buccal all N"` / `"lingual all N"` (`fill_empty_only: true` band entries)
- `"tooth N mobility 0–3"` and `"tooth N <site> furcation 0–3"` — **explicit tooth number required** (and explicit site on upper molars, where two lingual furcation sites exist per [perio-phase2.md](perio-phase2.md)) because after the 3rd site of a tooth the cursor has already advanced to the next tooth.

### Deterministic Homophone Normalization
Rather than over-boosting hotwords (which increases false digits from patient chatter), the deterministic parser normalizes common single-syllable digit homophones inside perio mode:
- `"oh"` → `0`, `"won"` → `1`, `"to"` / `"too"` → `2`, `"for"` → `4`, `"ate"` → `8`
- Separate single digits (`"one two"`) always parse as two consecutive sites (`1 mm`, `2 mm`), while `"twelve"` parses as `12 mm`.

### Required Clinical Safety & Scenario Compliance (`13b-perio-charting-safety.feature`)
1. **Unambiguous triplet (`W13b-26`):** A recognized triplet (`"3 4 5"`) commits all three sites in displayed site order and advances to the next site.
2. **Ambiguous recognition (`W13b-27`):** If confidence falls below threshold or two candidate digits tie (e.g., `"3"` vs. `"4"`), **nothing commits**, queued local bursts are discarded, the active target does **not** advance, voice pauses, and the screen prompts the clinician to confirm or correct.
3. **Delayed condition on out-of-frame tooth (`W13b-24`):** In v1 grammar (no remote-tooth target phrases), `"bleeding tooth 6 distal lingual"` while focused on tooth 3 is rejected as unsupported with an explanation and changes neither tooth (satisfying `W13b-24`). When v2 adds remote-tooth phrases, any tooth outside the visible target frame must be held for explicit target confirmation before writing.
4. **Patient switch stops capture (`W13b-29`):** Switching patients pauses voice capture and stops the mic track *before* the next patient opens; no later utterance writes until explicitly restarted in a confirmed session.
5. **Unsupported command (`W13b-30`):** Any unrecognized or unsupported phrase (e.g., `"record bone loss"`) reports that it is unsupported, offers manual entry, pauses capture, and leaves committed data unchanged.
6. **Operatory & patient binding:** Every voice perio utterance and its resulting `runChartCommands` write carry `{ chart_id, boot, room_epoch }` from the enrolled `chair` operatory's `operatory_room_state`; any mismatch is rejected without modifying either exam (matching the `W13b-34` invariant).
7. **Mic permission revoked (`W13b-35`):** Revoking browser microphone permission stops capture cleanly, leaves committed readings intact, and displays a clear notice explaining how to re-enable and resume.
8. **Pause on any refusal or held queue state (plus pause-race guard):** Any 4xx refusal or held `probeQueue.ts` state immediately stops the mic track, discards queued local bursts, pauses capture, and plays the refusal cue. Furthermore, `operatory_room_state.voice_paused` is checked **both** at `/api/voice/perio-utterance` **and** inside the `runChartCommands` store job whenever `input_source == 'voice'` — so even an utterance that was mid-inference when the clinician tapped Pause on the Sidekick Tablet cannot commit after the pause.
9. **Idle lock awareness (`ui/src/lib/idle.ts`):**
   - In **foot-pedal mode**, pressing the HID pedal key naturally fires `keydown` and resets `idle.ts`.
   - In **hands-free VAD mode**, call `idleWatcher.resetUntil(Date.now() + timeoutMs)` on `ui/src/lib/idle.ts` (no-op while paused/locked) **only when a voice perio reading successfully commits** — never on raw VAD speech or rejected/noisy utterances, so suction or patient conversation can never keep an idle station unlocked. That committed reading also updates `operatory_room_state.last_activity_at` and emits `room_activity` so a paired Sidekick Tablet in the same operatory stays awake while the hygienist probes ([quick-pin-sign-in.md](quick-pin-sign-in.md)).

### Earpiece Audio Cues (Preventing Position Drift)
Position drift (one missed digit shifting every subsequent reading by a site) is the #1 failure mode in hands-free perio. Pre-rendered audio clips routed to the headset earpiece via `<audio>.setSinkId` prioritize **position anchors**:
- **Default mode (`Tones + Key Echoes`):**
  - Soft tick on each committed depth (`0–9 mm` / `under`).
  - **Tooth-complete anchor:** Distinct subtle double-tick when the 3rd site of a tooth commits.
  - **Mandatory spoken clip** for:
    - **Pass changes & tooth jumps** (e.g., `"Upper lingual, tooth 16"`)
    - **Depths ≥10 mm** (`"Ten"`–`"Fifteen"`)
    - **Any refusal, ambiguity, or unsupported command** (`"Paused"`)
- **Optional full-echo mode:** Plays spoken digit clips for every committed reading.

---

## Pipeline 2: Push-to-Talk Clinical Note Dictation

Used for free-form clinical notes (`add_note_revision`, followed by explicit `sign_note` bound to `revision_hash`).

- **Desktop-first:** Triggered from a **`🎤 Dictate`** button inside the clinical note editor on any office-LAN HTTPS seat (`office_network` + `note.write`).
- **Review before save/sign:** Returned text inserts into the note draft where the clinician can edit with keyboard and mouse before saving or signing.
- **No dictated `entered_in_error` reasons on the Sidekick Tablet:** Because the Sidekick uses `inputmode="none"` (no text editing), dictated reasons cannot be corrected before being permanently stored in full ([docs/pitfalls.md](../pitfalls.md)). Tablet `entered_in_error` uses fixed preset chips only; free-text reasons remain on the primary keyboard workstation.

---

## Schema, Payload & API Changes

### `input_source` Storage & Wire Format
- **Allowed values:** `'keyboard' | 'voice' | 'touch' | 'device'`
  - Desktop keyboard / Quick Line / menu → `'keyboard'`
  - [Sidekick Tablet](sidekick-tablet.md) taps → `'touch'`
  - Voice perio → `'voice'`
  - Future external probe hardware → `'device'`
- **Core commands & event payloads (`src/perio.rs`, `src/chart_events/perio.rs`):** `NewPerioExam` gains `input_source: PerioInputSource` (defaulting to `Keyboard` when omitted; serialized explicitly on every `ExamEvent::Record` / `ExamEvent::AddReadings` chart event payload in `src/chart_events/perio.rs`). `add_perio_readings` and `revise_perio_exam` likewise accept optional `input_source` (defaulting to `'keyboard'` when omitted).
- **Projection (`schema/prakari/schema.sql`):** Add `input_source TEXT NOT NULL DEFAULT 'keyboard' CHECK (input_source IN ('keyboard', 'voice', 'touch', 'device'))` to `perio_site` and `perio_tooth` (written by the chart store fold from the event payload so exports, comparisons, and audits read it without replaying streams).
- **Wire payloads (`src/payloads.rs`, `ui/src/lib/api/types.ts`):** `NewPerioExamPayload` (in `src/payloads.rs`) and the `add_perio_readings` / `revise_perio_exam` payloads gain optional `input_source: Option<PerioInputSourcePayload>` (default `'keyboard'`, `deny_unknown_fields` preserved).

### Endpoints
- `GET /api/voice/status` — authenticated read reporting whether `prakari-voice` is running and models are installed.
- `POST /api/voice/perio-utterance` — requires an **enrolled `chair` operatory primary station** (device cookie, HTTPS on `office_network`) + authenticated session holding `chart.record`. Route-level `DefaultBodyLimit`: **512 KiB** (max 10 s of 16 kHz 16-bit mono PCM ≈ 320 KiB + metadata). Refuses immediately if `operatory_room_state.voice_paused` is true. Validates `(boot, room_epoch)` and monotonic `(capture_session_id, utterance_seq)`. Returns parsed tokens or ambiguity/unsupported response; client submits confirmed commands via `probeQueue.ts` → `runChartCommands` with `input_source: "voice"` and `(boot, room_epoch)` (where `voice_paused` and `(boot, room_epoch)` are re-checked atomically inside the store job).
- `POST /api/voice/transcribe` — requires authenticated session on `office_network` (HTTPS) holding `note.write` (works on enrolled or unenrolled seats). Route-level `DefaultBodyLimit`: **4 MiB** (max 120 s of 16 kHz 16-bit mono PCM ≈ 3.84 MiB + header, overriding Axum's 2 MiB default on this route only). Returns `{ text, duration_ms }`.

### Concurrency Guardrails
- `prakari-voice` runs inference on a bounded worker pool (e.g., max 2 concurrent batch note jobs; priority lane for short perio utterances) so dictation never starves SQLite writes or HTTP handlers.

### ADR 0011 Offline Fallback Behavior
Per [ADR 0011](../adr/0011-lan-tls.md) decision 7, if the office loses internet *and* seats fall back to plain HTTP (`prakari.local`), browsers treat the page as an insecure context and block `getUserMedia` / `AudioWorklet`:
- **When HTTPS stays cached or local router DNS resolves `<label>.lan.<domain>`:** Voice continues working completely offline (Parakeet + Silero VAD need zero internet). Setup docs should recommend a local DNS override on the office router for offices that rely on voice perio.
- **When forced onto plain HTTP (`prakari.local`):** Voice buttons disable cleanly with a plain notice (`"Voice requires encrypted office connection; use keyboard entry."`), and keyboard probe mode + Quick Line remain 100% functional.

---

## Phased Rollout

1. **Phase 0 — Reference PC Spike:** Benchmark `prakari-voice` (`sherpa-onnx` + Silero VAD + Parakeet TDT 0.6B v2 INT8) on a CPU-only office PC for latency, concurrency, dental vocabulary accuracy, and usable confidence scoring (`W13b-27`).
2. **Phase 1 — Desktop Note Dictation:** Ship `prakari-voice` supervised child process, `prakari-admin voice install`, and `POST /api/voice/transcribe` (4 MiB limit) wired into `add_note_revision`.
3. **Phase 2 — Voice Perio v1:** Depends on enrolled `chair` stations + `operatory_room_state` from [quick-pin-sign-in.md](quick-pin-sign-in.md) Phase 2 (introduces `idleWatcher.resetUntil` on `ui/src/lib/idle.ts` if Sidekick Phase 1 has not landed yet; `room_activity` peer broadcast activates once Sidekick Phase 1 adds `GET /api/stations/current/events`). Add `input_source` schema/payload, `probeDepth(0–15)` in `probePath.ts`, `POST /api/voice/perio-utterance`, serialized `(capture_session_id, utterance_seq)`, foot-pedal hold-to-talk + VAD mode, pre-rendered earpiece clips via `<audio>.setSinkId`, committed-reading VAD idle reset, write-time `voice_paused` check, and full `W13b-24/26/27/29/30/35` test coverage.
4. **Phase 3 — Sidekick Mute Companion & v2 Grammar:** Wire server-enforced `voice_paused` from the paired [Sidekick Tablet](sidekick-tablet.md) via `POST /api/stations/current/voice-pause` + `GET /api/stations/current/events`, and expand grammar to recession, mobility, furcation, and band fills.

---

## Decisions Made & Open Question

### Settled
- **Model:** Single model — **Parakeet TDT 0.6B v2 (English, INT8 ONNX)** + Silero VAD in a supervised `prakari-voice` loopback child process.
- **Readback:** Pre-rendered offline audio clips routed via `<audio>.setSinkId` (never `speechSynthesis`, which cannot target a headset sink) — tones + tooth-complete anchors by default, spoken clips for pass changes, `≥10 mm`, and pauses/refusals.
- **Resume:** Tap, foot pedal, or key only — no wake phrase.
- **Ordering:** Strictly serialized one-in-flight utterance POST with monotonic `(capture_session_id, utterance_seq)` and local queue discard on ambiguity/refusal.
- **Station requirement:** Voice perio requires an enrolled `chair` operatory primary station; note dictation works on any office-LAN HTTPS seat.

### Open Question
1. **Owner scope decision:** Reopen `W13b-24, 26, 27, 29, 30, 35` (`out: voice input`) in `docs/behavior/scenario-map.tsv` and add scenario rows for clinical note dictation (keeping external electronic probe hardware `W13b-31, 32, 33, 34` out of scope for now)?
