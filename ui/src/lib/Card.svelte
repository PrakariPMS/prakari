<script lang="ts">
  import type { AppointmentPayload, ReservationRolePayload } from './api/types';
  import { clinicianLanes, laneCount, tintFor } from './layout';
  import { waitingChip } from './menu/appointment';
  import { formatCents } from './menu/ledger';
  import { displayName, minutesOfDay, visitCardLabel, visitCardRange, visitRange } from './time';

  type Props = {
    card: AppointmentPayload;
    from: number;
    to: number;
    top: number;
    height: number;
    privacy: boolean;
    selected: boolean;
    current: boolean;
    outside: boolean;
    now: Date;
    lane: number;
    shareCount: number;
    movable: boolean;
    dragging: boolean;
    dimmed?: boolean;
    jumpBadge?: number | null;
    nameMatch?: boolean;
    activeMatch?: boolean;
    placedStart?: string;
    placedEnd?: string;
    examInsideHygiene?: boolean;
    noteLane?: boolean;
    onselect: (id: string) => void;
    ongrab: (event: PointerEvent, card: AppointmentPayload) => void;
  };

  const EXAM_INSIDE_HYGIENE = 'Exam inside hygiene visit';
  const VERIFY_COVERAGE = 'Verify eligibility';
  const TRY_IN = 'Try-in';

  let {
    card,
    from,
    to,
    top,
    height,
    privacy,
    selected,
    current,
    outside,
    now,
    lane,
    shareCount,
    movable,
    dragging,
    dimmed = false,
    jumpBadge = null,
    nameMatch = false,
    activeMatch = false,
    placedStart,
    placedEnd,
    examInsideHygiene = false,
    noteLane = false,
    onselect,
    ongrab,
  }: Props = $props();

  const roleColor: Record<ReservationRolePayload, string> = {
    hygienist: 'var(--role-hygienist)',
    dentist: 'var(--role-dentist)',
    operatory: 'transparent',
    patient: 'transparent',
  };

  const lanes = $derived(clinicianLanes(card));
  const stripWidth = $derived(Math.max(laneCount(lanes), 1) * 4 + (Math.max(laneCount(lanes), 1) - 1) * 2);
  const strips = $derived(
    lanes.map((entry) => {
      const date = card.starts_local.slice(0, 10);
      const share = (local: string) =>
        Math.max(0, Math.min(1, (minutesOfDay(date, local) - from) / Math.max(to - from, 1)));
      const start = share(entry.segment.starts_local);
      const end = share(entry.segment.ends_local);
      return {
        key: `${entry.segment.role}-${entry.segment.provider_id}-${entry.segment.starts_local}`,
        title: `${entry.segment.provider_name} ${entry.segment.role}`,
        left: entry.lane * 6,
        top: (start * 100).toFixed(2),
        height: ((end - start) * 100).toFixed(2),
        color: roleColor[entry.segment.role],
      };
    }),
  );
  const tint = $derived(tintFor(card.appointment_type?.color));
  const emergency = $derived(card.appointment_type?.is_emergency === true);
  const checkedOut = $derived(card.status === 'completed' || card.flow === 'checked_out');
  const seated = $derived(card.flow === 'seated');
  const arrived = $derived(card.flow === 'arrived');
  const noShow = $derived(card.status === 'no-show');
  const muted = $derived(checkedOut || noShow);
  const name = $derived(displayName(card.patient_name, privacy));
  const shownStart = $derived(placedStart ?? card.starts_local);
  const shownEnd = $derived(placedEnd ?? card.ends_local);
  const range = $derived(visitCardRange(shownStart, shownEnd));
  const rangeTitle = $derived(shownStart.slice(0, 10) === shownEnd.slice(0, 10) ? undefined : visitRange(shownStart, shownEnd));
  const length = $derived(Math.max(to - from, 1));
  const chip = $derived(
    noShow
      ? 'No-show'
      : checkedOut
        ? 'Checked out'
        : arrived
          ? waitingChip(card.arrived_at, now)
          : seated
            ? 'In chair'
            : outside
              ? 'Outside zone'
              : '',
  );
  const confirmation = $derived(
    card.confirmation === 'confirmed'
      ? 'Confirmed'
      : card.confirmation === 'left message'
        ? 'Left message'
        : card.confirmation === 'unconfirmed'
          ? 'Unconfirmed'
          : '',
  );
  const codes = $derived(card.procedure_codes.join(' · '));
  const clinicians = $derived(
    [...new Set(lanes.map((entry) => entry.segment.provider_name))].join(' · '),
  );
  const label = $derived(
    [
      name,
      examInsideHygiene ? EXAM_INSIDE_HYGIENE : undefined,
      card.appointment_type?.name,
      visitCardLabel(shownStart, shownEnd),
      chip || undefined,
      card.lab?.is_try_in ? TRY_IN : undefined,
      card.verify_coverage ? VERIFY_COVERAGE : undefined,
      confirmation || undefined,
      selected ? 'selected' : undefined,
    ]
      .filter(Boolean)
      .join(', '),
  );
</script>

<button
  type="button"
  class="card"
  class:selected
  class:current
  data-current-patient={current}
  class:hatch={noShow}
  class:checked-out={checkedOut}
  class:ring={seated}
  class:noshow={noShow}
  class:movable
  class:dragging
  class:dimmed
  class:note-lane-card={noteLane}
  class:name-match={nameMatch}
  class:active-match={activeMatch}
  data-movable={movable}
  data-dimmed={dimmed}
  data-name-match={nameMatch ? 'true' : undefined}
  data-active-match={activeMatch ? 'true' : undefined}
  data-note-lane={noteLane ? 'true' : undefined}
  class:shared={shareCount > 1}
  data-testid="appointment-card"
  data-appointment-id={card.appointment_id}
  data-status={card.status}
  aria-label={label}
  aria-pressed={selected}
  style:top="{top}px"
  style:height="{height}px"
  style:--lane={lane}
  style:--lanes={shareCount}
  style:--fill={tint.fill}
  style:--ink={tint.ink}
  style:--border={tint.border}
  style:padding-left="{noteLane ? (lanes.length > 0 ? 3 + stripWidth + 4 : 5) : 3 + stripWidth + 7}px"
  onclick={() => onselect(card.appointment_id)}
  onpointerdown={(event) => {
    if (movable) ongrab(event, card);
  }}
>
  <span class="strip" class:faded={muted} aria-hidden="true" style:width="{stripWidth}px">
    {#each strips as strip (strip.key)}
      <span
        class="seg"
        title={strip.title}
        style:left="{strip.left}px"
        style:top="{strip.top}%"
        style:height="{strip.height}%"
        style:background={strip.color}
      ></span>
    {/each}
  </span>
  <span class="body">
    <span class="row">
      {#if jumpBadge !== null}
        <span class="jump-badge mono" data-testid="card-jump-badge">{jumpBadge}</span>
      {/if}
      <span class="name" class:struck={noShow}>{name}</span>
      {#if emergency}
        <span class="emergency-mark" data-testid="card-emergency-mark">Emerg.</span>
      {/if}
      {#if outside}
        <span class="glyph" role="img" aria-label="Outside preference zone" title="Outside preference zone">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="var(--warn-ink)" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4l9 16H3z"></path><path d="M12 10v4M12 17v.01"></path></svg>
        </span>
      {/if}
      {#if card.medical_alert}
        <span class="glyph" data-testid="medical-alert-glyph" role="img" aria-label="Medical alert" title="Medical alert">
          <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="var(--alert)" stroke-width="1.4" stroke-linecap="round"><rect x="1" y="1" width="12" height="12" rx="2"></rect><path d="M7 3.8v6.4M3.8 7h6.4"></path></svg>
        </span>
      {/if}
      {#if !muted}
        <span class="glyphs">
          {#if card.confirmation === 'confirmed'}
            <span class="glyph" role="img" aria-label="Confirmed" title="Confirmed"><svg width="14" height="14" viewBox="0 0 14 14"><circle cx="7" cy="7" r="6" fill="currentColor"></circle><path d="M4.3 7.2l1.9 1.9 3.5-3.9" fill="none" stroke="#ffffff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"></path></svg></span>
          {:else if card.confirmation === 'left message'}
            <span class="glyph" role="img" aria-label="Left message" title="Left message"><svg width="14" height="14" viewBox="0 0 14 14"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4"></circle><path d="M7 1.5a5.5 5.5 0 0 0 0 11z" fill="currentColor"></path><path d="M8.3 5.3q.2 2.4 2.6 2.6" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"></path></svg></span>
          {:else if card.confirmation === 'unconfirmed'}
            <span class="glyph" role="img" aria-label="Unconfirmed" title="Unconfirmed"><svg width="14" height="14" viewBox="0 0 14 14"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.4"></circle></svg></span>
          {/if}
          {#if card.time_review}
            <span class="glyph" role="img" aria-label="Time review needed" title="Time review needed"><svg width="14" height="14" viewBox="0 0 14 14"><circle cx="7" cy="7" r="5.5" fill="none" stroke="currentColor" stroke-width="1.3"></circle><path d="M7 4v3.2l2 1.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"></path></svg></span>
          {/if}
        </span>
      {/if}
    </span>
    <span class="row wrap">
      <span class="mono time" title={rangeTitle}>{range}</span>
      {#if chip}
        <span
          class="chip"
          class:warn={arrived || (outside && !checkedOut && !seated && !noShow)}
          class:seat={seated}
          class:grey={noShow}
          class:check={checkedOut}
        >
          {#if checkedOut}
            <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5"></path></svg>
          {/if}
          {chip}
        </span>
      {/if}
    </span>
    {#if card.lab?.is_try_in}
      <span class="row wrap">
        <span class="chip warn" data-testid="card-try-in">{TRY_IN}</span>
      </span>
    {/if}
    {#if card.verify_coverage}
      <span class="row wrap">
        <span class="chip warn" data-testid="card-verify-coverage">{VERIFY_COVERAGE}</span>
      </span>
    {/if}
    {#if card.missing_forms_count !== null && card.missing_forms_count > 0}
      <span class="row wrap">
        <span class="forms-chip" data-testid="card-forms-missing">Forms missing · {card.missing_forms_count}</span>
      </span>
    {/if}
    {#if card.deposit !== null}
      <span class="row wrap">
        {#if card.deposit.status === 'pending_deposit'}
          <span class="deposit-badge pending" data-testid="card-deposit-badge">Deposit required {formatCents(card.deposit.required_cents)}</span>
        {:else if card.deposit.status === 'held'}
          <span class="deposit-badge held" data-testid="card-deposit-badge">Deposit held</span>
        {:else if card.deposit.status === 'applied'}
          <span class="deposit-badge applied" data-testid="card-deposit-badge">Deposit applied</span>
        {/if}
      </span>
    {/if}
    {#if examInsideHygiene}
      <span class="exam-note">{EXAM_INSIDE_HYGIENE}</span>
    {/if}
    {#if height >= 60 && codes}
      <span class="mono codes">{codes}</span>
    {/if}
    {#if height >= 96 && clinicians}
      <span class="clinicians">{clinicians}</span>
    {/if}
  </span>
</button>

<style>
  .card {
    position: absolute;
    left: 4px;
    right: 4px;
    z-index: 3;
    margin: 0;
    padding: 5px 7px 4px 14px;
    display: block;
    overflow: hidden;
    text-align: left;
    font-size: 12.5px;
    color: var(--ink);
    background-color: var(--fill);
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    box-shadow: var(--shadow);
    transition:
      box-shadow 0.12s ease,
      transform 0.12s ease;
  }

  .card:hover {
    box-shadow:
      0 6px 16px rgba(16, 24, 40, 0.14),
      0 1px 2px rgba(16, 24, 40, 0.08);
    z-index: 8;
  }

  .card.movable {
    cursor: grab;
    touch-action: none;
  }

  .card.dimmed {
    opacity: 0.35;
  }

  .card.name-match {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
    z-index: 9;
  }

  .card.active-match {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    z-index: 10;
  }

  .jump-badge {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border-radius: 5px;
    background: var(--accent);
    color: var(--surface);
    font-size: var(--text-xs);
    font-weight: 700;
    line-height: 1;
  }

  .card.dragging {
    opacity: 0.45;
    cursor: grabbing;
  }

  .card.selected {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
    transform: translateY(-1px);
    z-index: 5;
  }

  .card.current {
    box-shadow: inset 0 0 0 2px var(--accent-line);
  }

  .card.ring {
    outline: 2px solid var(--accent);
  }

  .card.checked-out {
    background-color: var(--done-fill);
    border-color: var(--done-border);
    color: var(--muted);
  }

  .card.noshow {
    z-index: 2;
    background-color: var(--noshow-fill);
    border-color: var(--noshow-border);
    color: var(--muted);
  }

  .card.noshow.selected {
    z-index: 5;
  }

  .card.noshow:hover {
    z-index: 8;
  }

  .card.shared {
    right: auto;
    width: calc((100% - 8px) / var(--lanes) - 4px);
    left: calc(4px + var(--lane) * (100% - 8px) / var(--lanes));
  }

  .strip {
    position: absolute;
    left: 3px;
    top: 4px;
    bottom: 4px;
  }

  .strip.faded {
    opacity: 0.3;
  }

  .seg {
    position: absolute;
    width: 4px;
    border-radius: 2px;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .row.wrap {
    flex-wrap: wrap;
    gap: 0 6px;
  }

  .name {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    font-size: 12.5px;
    line-height: 16px;
    color: var(--ink);
  }

  .checked-out .name,
  .noshow .name {
    color: var(--muted);
  }

  .name.struck {
    text-decoration: line-through;
  }

  .glyphs {
    margin-left: auto;
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--ink);
  }

  .glyph {
    display: inline-flex;
    flex: none;
  }

  .time,
  .exam-note {
    flex: none;
    font-size: 11px;
    line-height: 15px;
    white-space: nowrap;
  }

  .exam-note {
    color: var(--secondary);
  }

  .codes {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    line-height: 15px;
  }

  .clinicians {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 11px;
    line-height: 15px;
    margin-top: 2px;
  }

  .chip {
    margin-left: auto;
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 600;
    white-space: nowrap;
    background: transparent;
    color: var(--secondary);
  }

  .chip.warn {
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .emergency-mark {
    flex: none;
    display: inline-flex;
    align-items: center;
    height: 16px;
    padding: 0 5px;
    border: 1px solid var(--emer-bd);
    border-radius: var(--chip-radius);
    background: var(--emer-bg);
    color: var(--emer-ink);
    font-size: var(--text-xs);
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
  }

  .forms-chip {
    margin-left: auto;
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .deposit-badge {
    margin-left: auto;
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .deposit-badge.held,
  .deposit-badge.applied {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .chip.seat {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .chip.grey {
    background: var(--hairline);
    color: var(--noshow-chip);
  }

  .card.note-lane-card:not(.shared) {
    left: 2px;
    right: 2px;
  }

  .card.note-lane-card {
    padding: 3px 5px;
    font-size: var(--text-xs);
  }

  .card.note-lane-card .body {
    gap: 0;
  }

  .card.note-lane-card .row {
    gap: 3px;
  }

  .card.note-lane-card .name {
    font-size: var(--text-xs);
    line-height: 14px;
  }

  .card.note-lane-card .time {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: var(--text-xs);
    line-height: 13px;
  }

  .card.note-lane-card .codes {
    font-size: var(--text-xs);
    line-height: 13px;
  }

  .card.note-lane-card .clinicians {
    display: none;
  }

  .card.note-lane-card .glyphs {
    gap: 2px;
  }

  .card.note-lane-card .chip {
    padding: 0 4px;
  }

  .card.note-lane-card .forms-chip,
  .card.note-lane-card .deposit-badge {
    display: inline-block;
    max-width: 100%;
    padding: 0 4px;
    line-height: 16px;
    text-overflow: ellipsis;
  }
</style>
