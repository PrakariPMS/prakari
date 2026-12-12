<script lang="ts">
  import type { AppointmentPayload, BlockoutPayload, DayBookPayload, OperatoryKindPayload } from './api/types';
  import Card from './Card.svelte';
  import {
    NOTE_LANE_WIDTH_WEIGHT,
    appointmentSpan,
    availabilityFor,
    blockoutsFor,
    emptyGapAt,
    emptyZoneStretches,
    gridRange,
    orderedOperatories,
    outsideZone,
    visibleAppointments,
    zoneSpan,
    zoneTint,
    zonesFor,
  } from './layout';
  import { clinicianPlacement, hygieneExamBlock, providerColumns, type ScheduleView } from './views';
  import {
    columnIndexAt,
    dropTarget,
    edgeScrollStep,
    localAt,
    sameTarget,
    scrollRoom,
    type DropTarget,
  } from './drag';
  import { cliniciansInChair, operatoryNumber, type ChairClinician } from './chairClinicians';
  import { visibleColumnCards } from './scheduleJump';
  import {
    cardRange,
    clock,
    hourLabel,
    hoursBooked,
    initials,
    longRange,
    minutesOfDay,
    visitTimes,
  } from './time';

  export type Density = 'comfortable' | 'compact';

  export type OpeningGap = {
    operatoryId: string;
    startsLocal: string;
    endsLocal: string;
  };

  export type MoveTarget = {
    operatoryId: string;
    startsLocal: string;
  };

  export type EmptyGap = {
    operatoryId: string;
    operatoryName: string;
    from: number;
    to: number;
    startsLocal: string;
    durationMinutes: number;
  };

  type Verdict = 'checking' | 'free' | 'conflict';

  type Drag = {
    card: AppointmentPayload;
    startX: number;
    startY: number;
    active: boolean;
    grabMinutes: number;
    duration: number;
    crossesMidnight: boolean;
    origin: DropTarget;
    target: DropTarget;
    verdict: Verdict;
    message: string;
  };

  const DRAG_THRESHOLD = 4;

  type Props = {
    book: DayBookPayload;
    privacy: boolean;
    currentPatientId: string | null;
    density: Density;
    view?: ScheduleView;
    selectedId: string | null;
    nowMinutes: number | null;
    now: Date;
    onselect: (id: string) => void;
    openings?: readonly OpeningGap[];
    previewMove?: (card: AppointmentPayload, target: MoveTarget) => Promise<string | null>;
    onmove?: (card: AppointmentPayload, target: MoveTarget) => void;
    onemptygap?: (gap: EmptyGap) => void;
    canMove?: boolean;
    dimmed?: ReadonlySet<string>;
    jumpColumn?: number | null;
    matchedIds?: ReadonlySet<string>;
    activeMatchId?: string | null;
  };

  let {
    book,
    privacy,
    currentPatientId,
    density,
    view = 'operatory',
    selectedId,
    nowMinutes,
    now,
    onselect,
    openings = [],
    previewMove,
    onmove,
    onemptygap,
    canMove = false,
    dimmed = new Set(),
    jumpColumn = null,
    matchedIds = new Set(),
    activeMatchId = null,
  }: Props = $props();

  const WATERMARK_MINIMUM = 30;

  const ppm = $derived(density === 'compact' ? 1.4 : 2);
  const range = $derived(gridRange(book));
  const height = $derived(Math.round((range.to - range.from) * ppm));
  const y = (minutes: number) => Math.round((minutes - range.from) * ppm);
  const cards = $derived(visibleAppointments(book));
  const colorsByType = $derived(
    new Map(
      book.appointments.flatMap((card) =>
        card.appointment_type ? [[card.appointment_type.id, card.appointment_type.color] as const] : [],
      ),
    ),
  );

  const hours = $derived.by(() => {
    const marks: number[] = [];
    for (let minute = Math.ceil(range.from / 60) * 60; minute <= range.to; minute += 60) {
      marks.push(minute);
    }
    return marks;
  });

  const lines = $derived.by(() => {
    const marks: { minute: number; strong: boolean }[] = [];
    for (let minute = Math.ceil(range.from / 30) * 30; minute <= range.to; minute += 30) {
      marks.push({ minute, strong: minute % 60 === 0 });
    }
    return marks;
  });

  const operatoryColumns = $derived.by(() => {
    let chairIndex = 0;
    return orderedOperatories(book.operatories).map((operatory) => {
      const noteLane = operatory.kind === 'note_lane';
      const columnCards = cards.filter((card) => card.operatory_id === operatory.id);
      const number = noteLane ? null : operatoryNumber(chairIndex++);
      return {
        key: operatory.id,
        name: operatory.name,
        kind: operatory.kind as OperatoryKindPayload,
        sub: noteLane ? 'Notes' : hoursBooked(operatory.available_minutes, operatory.open_minutes),
        availability: availabilityFor(book, operatory.id),
        blockouts: blockoutsFor(book, operatory.id),
        zones: zonesFor(book, operatory.id).map((zone) => ({
          zone,
          tint: zoneTint(zone, colorsByType),
          span: zoneSpan(book, zone),
          stretches: emptyZoneStretches(book, operatory.id, zone, WATERMARK_MINIMUM),
        })),
        cards: columnCards,
        gaps: openings.filter((gap) => gap.operatoryId === operatory.id),
        number,
        clinicians: noteLane ? ([] as ChairClinician[]) : cliniciansInChair(columnCards),
      };
    });
  });

  const providerGridColumns = $derived(
    providerColumns(book).map((column) => ({
      key: column.id,
      name: column.name,
      kind: 'chair' as OperatoryKindPayload,
      sub: hoursBooked(column.bookedMinutes, 0),
      availability: column.availability,
      blockouts: [] as BlockoutPayload[],
      zones: [] as typeof operatoryColumns[number]['zones'],
      cards: column.cards,
      gaps: [] as OpeningGap[],
      number: null as string | null,
      clinicians: [] as ChairClinician[],
    })),
  );

  const byProvider = $derived(view === 'provider');
  const columns = $derived(byProvider ? providerGridColumns : operatoryColumns);
  const columnWeights = $derived(
    columns.map((column) => (!byProvider && column.kind === 'note_lane' ? NOTE_LANE_WIDTH_WEIGHT : 1)),
  );
  const totalColumnWeight = $derived(columnWeights.reduce((sum, weight) => sum + weight, 0));
  const gridTemplateColumns = $derived(
    columns
      .map((column) =>
        !byProvider && column.kind === 'note_lane'
          ? `minmax(calc(var(--col-min) * ${NOTE_LANE_WIDTH_WEIGHT}), ${NOTE_LANE_WIDTH_WEIGHT}fr)`
          : 'minmax(var(--col-min), 1fr)',
      )
      .join(' '),
  );
  const columnTestId = $derived(byProvider ? 'provider-column' : 'operatory-column');
  const headerTestId = $derived(byProvider ? 'provider-header' : 'operatory-header');

  function blockSpan(card: AppointmentPayload, providerId: string | null): { from: number; to: number } {
    if (providerId === null) return appointmentSpan(book, card);
    const placed = clinicianPlacement(book.date, card, providerId);
    return { from: placed.from, to: placed.to };
  }

  function overlaps(left: AppointmentPayload, right: AppointmentPayload, providerId: string | null): boolean {
    const first = blockSpan(left, providerId);
    const second = blockSpan(right, providerId);
    return first.from < second.to && second.from < first.to;
  }

  function share(
    card: AppointmentPayload,
    cards: AppointmentPayload[],
    providerId: string | null,
  ): { lane: number; lanes: number } {
    const peers = cards.filter(
      (other) => other.appointment_id !== card.appointment_id && overlaps(card, other, providerId),
    );
    if (peers.length === 0) return { lane: 0, lanes: 1 };
    const group = [card, ...peers].sort((left, right) => {
      const missed = (entry: AppointmentPayload) => (entry.status === 'no-show' ? 0 : 1);
      return missed(left) - missed(right) || (left.appointment_id < right.appointment_id ? -1 : 1);
    });
    return {
      lane: group.findIndex((entry) => entry.appointment_id === card.appointment_id),
      lanes: group.length,
    };
  }

  let colsElement: HTMLElement | undefined = $state();
  let scrollerElement: HTMLElement | undefined = $state();
  let scrollTick = $state(0);

  export function scrollByHours(hours: number): void {
    if (scrollerElement === undefined) return;
    scrollerElement.scrollTop += Math.round(hours * 60 * ppm);
    scrollTick += 1;
  }

  export function columnCount(): number {
    return columns.length;
  }

  function positionedInColumn(columnIndex: number): Array<{ id: string; top: number; height: number }> {
    const column = columns[columnIndex];
    if (column === undefined) return [];
    const providerId = byProvider ? column.key : null;
    return column.cards.map((card) => {
      const placed = providerId === null ? null : clinicianPlacement(book.date, card, providerId);
      const span = placed ?? appointmentSpan(book, card);
      return {
        id: card.appointment_id,
        top: y(span.from) + 1,
        height: Math.round((span.to - span.from) * ppm) - 2,
      };
    });
  }

  export function visibleCardIdsInColumn(columnIndex: number): string[] {
    const positioned = positionedInColumn(columnIndex);
    if (scrollerElement === undefined) {
      return positioned.sort((a, b) => a.top - b.top).map((c) => c.id);
    }
    const headHeight = scrollerElement.querySelector('.head')?.getBoundingClientRect().height ?? 56;
    return visibleColumnCards(positioned, scrollerElement.scrollTop, scrollerElement.clientHeight, headHeight);
  }

  export function scrollToCard(appointmentId: string): void {
    if (scrollerElement === undefined) return;
    const node = scrollerElement.querySelector(`[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`);
    if (node instanceof HTMLElement) {
      node.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      scrollTick += 1;
    }
  }

  const jumpBadges = $derived.by(() => {
    void scrollTick;
    const map = new Map<string, number>();
    if (jumpColumn === null) return map;
    const visibleIds = visibleCardIdsInColumn(jumpColumn);
    visibleIds.slice(0, 9).forEach((id, index) => {
      map.set(id, index + 1);
    });
    return map;
  });
  let drag = $state<Drag | null>(null);
  let previewGeneration = 0;
  let lastPointer: { clientX: number; clientY: number } | null = null;
  let edgeScrollFrame = 0;
  let edgeScrollLive = true;

  function moveTarget(target: DropTarget): MoveTarget | null {
    const column = columns[target.column];
    if (!column || byProvider) return null;
    return { operatoryId: column.key, startsLocal: localAt(book.date, target.from) };
  }

  function pointerTarget(pointer: { clientX: number; clientY: number }, current: Drag): DropTarget | null {
    if (!colsElement) return null;
    const box = colsElement.getBoundingClientRect();
    return dropTarget(
      { width: box.width, columns: columns.length, columnWeights, range, pixelsPerMinute: ppm },
      { x: pointer.clientX - box.left, y: pointer.clientY - box.top, grabMinutes: current.grabMinutes },
      current.duration,
      current.crossesMidnight,
    );
  }

  function scrollEdges(pointer: { clientX: number; clientY: number }): { x: number; y: number } {
    if (scrollerElement === undefined) return { x: 0, y: 0 };
    const box = scrollerElement.getBoundingClientRect();
    const head = scrollerElement.querySelector('.head');
    const top = head === null ? box.top : head.getBoundingClientRect().bottom;
    return {
      x: edgeScrollStep(pointer.clientX, box.left, box.right),
      y: edgeScrollStep(pointer.clientY, top, box.bottom),
    };
  }

  function towardEdge(pointer: number, start: number, step: number): boolean {
    if (step === 0) return false;
    return step > 0 ? pointer > start : pointer < start;
  }

  function directedScroll(pointer: { clientX: number; clientY: number }, current: Drag): { x: number; y: number } {
    const step = scrollEdges(pointer);
    const x = towardEdge(pointer.clientX, current.startX, step.x) ? step.x : 0;
    const y = towardEdge(pointer.clientY, current.startY, step.y) ? step.y : 0;
    if (scrollerElement === undefined) return { x, y };
    return {
      x: scrollRoom(x, scrollerElement.scrollLeft, scrollerElement.scrollWidth - scrollerElement.clientWidth),
      y: scrollRoom(y, scrollerElement.scrollTop, scrollerElement.scrollHeight - scrollerElement.clientHeight),
    };
  }

  function settleDrop(current: Drag, pointer: { clientX: number; clientY: number }) {
    const target = pointerTarget(pointer, current);
    if (target === null || sameTarget(target, current.target)) return;
    current.target = target;
    current.message = '';
    if (sameTarget(target, current.origin)) {
      current.verdict = 'free';
      previewGeneration += 1;
      return;
    }
    current.verdict = 'checking';
    void preview(current, target);
  }

  function cancelEdgeScroll() {
    if (edgeScrollFrame === 0) return;
    cancelAnimationFrame(edgeScrollFrame);
    edgeScrollFrame = 0;
  }

  function stepEdgeScroll() {
    edgeScrollFrame = 0;
    if (!edgeScrollLive) return;
    const current = drag;
    const pointer = lastPointer;
    if (current === null || !current.active || pointer === null || scrollerElement === undefined) return;
    const step = directedScroll(pointer, current);
    if (step.x === 0 && step.y === 0) return;
    scrollerElement.scrollTop += step.y;
    scrollerElement.scrollLeft += step.x;
    settleDrop(current, pointer);
    if (!edgeScrollLive || drag !== current) return;
    edgeScrollFrame = requestAnimationFrame(stepEdgeScroll);
  }

  function ensureEdgeScroll() {
    if (edgeScrollFrame !== 0) return;
    edgeScrollFrame = requestAnimationFrame(stepEdgeScroll);
  }

  function grab(event: PointerEvent, card: AppointmentPayload) {
    if (event.button !== 0 || drag !== null || !colsElement) return;
    const span = appointmentSpan(book, card);
    const box = colsElement.getBoundingClientRect();
    const pointerMinutes = range.from + (event.clientY - box.top) / ppm;
    const origin: DropTarget = {
      column: columns.findIndex((column) => column.key === card.operatory_id),
      from: span.from,
    };
    drag = {
      card,
      startX: event.clientX,
      startY: event.clientY,
      active: false,
      grabMinutes: pointerMinutes - span.from,
      duration: visitTimes(card.starts_local, card.ends_local, book.timezone).minutes,
      crossesMidnight: card.ends_local.slice(0, 10) > card.starts_local.slice(0, 10),
      origin,
      target: origin,
      verdict: 'free',
      message: '',
    };
    window.addEventListener('pointermove', follow);
    window.addEventListener('pointerup', release);
    window.addEventListener('pointercancel', abandon);
    window.addEventListener('keydown', escape, true);
  }

  function follow(event: PointerEvent) {
    const current = drag;
    if (current === null) return;
    const pointer = { clientX: event.clientX, clientY: event.clientY };
    lastPointer = pointer;
    if (!current.active) {
      const distance = Math.hypot(event.clientX - current.startX, event.clientY - current.startY);
      if (distance < DRAG_THRESHOLD) return;
      current.active = true;
    }
    settleDrop(current, pointer);
    const step = directedScroll(pointer, current);
    if (step.x === 0 && step.y === 0) cancelEdgeScroll();
    else ensureEdgeScroll();
  }

  async function preview(current: Drag, target: DropTarget) {
    const generation = ++previewGeneration;
    const move = moveTarget(target);
    if (move === null || previewMove === undefined) return;
    let message: string | null;
    try {
      message = await previewMove(current.card, move);
    } catch {
      message = null;
    }
    if (generation !== previewGeneration || drag !== current) return;
    current.verdict = message === null ? 'free' : 'conflict';
    current.message = message ?? '';
  }

  function finish() {
    cancelEdgeScroll();
    lastPointer = null;
    window.removeEventListener('pointermove', follow);
    window.removeEventListener('pointerup', release);
    window.removeEventListener('pointercancel', abandon);
    window.removeEventListener('keydown', escape, true);
    previewGeneration += 1;
    drag = null;
  }

  $effect(() => {
    edgeScrollLive = true;
    return () => {
      edgeScrollLive = false;
      cancelEdgeScroll();
    };
  });

  $effect(() => {
    const element = colsElement;
    if (element === undefined) return;
    const handleClick = (event: MouseEvent) => {
      if (byProvider || drag !== null || onemptygap === undefined) return;
      if (event.button !== 0) return;
      if (
        event.target instanceof Element &&
        event.target.closest('[data-testid="appointment-card"], [data-testid="blockout"]') !== null
      ) {
        return;
      }
      const cols = columns;
      if (cols.length === 0) return;
      const box = element.getBoundingClientRect();
      if (box.width <= 0) return;
      const colIndex = columnIndexAt(event.clientX - box.left, box.width, columnWeights);
      if (colIndex < 0 || colIndex >= cols.length) return;
      const column = cols[colIndex];
      if (column.kind === 'note_lane') return;
      const clickedMinutes = range.from + (event.clientY - box.top) / ppm;
      const gap = emptyGapAt(book, column.key, clickedMinutes);
      if (gap === null) return;
      event.stopPropagation();
      onemptygap({
        operatoryId: column.key,
        operatoryName: column.name,
        from: gap.from,
        to: gap.to,
        startsLocal: localAt(book.date, gap.from),
        durationMinutes: gap.to - gap.from,
      });
    };
    element.addEventListener('click', handleClick);
    return () => {
      element.removeEventListener('click', handleClick);
    };
  });

  function swallowClick() {
    const stop = (event: Event) => {
      event.stopPropagation();
      event.preventDefault();
    };
    window.addEventListener('click', stop, { capture: true, once: true });
    setTimeout(() => window.removeEventListener('click', stop, true), 0);
  }

  function release() {
    const current = drag;
    finish();
    if (current === null || !current.active) return;
    swallowClick();
    if (sameTarget(current.target, current.origin)) return;
    const move = moveTarget(current.target);
    if (move !== null) onmove?.(current.card, move);
  }

  function abandon() {
    const current = drag;
    finish();
    if (current?.active) swallowClick();
  }

  function escape(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    abandon();
  }

  const ghost = $derived.by(() => {
    if (drag === null || !drag.active) return null;
    const from = drag.target.from;
    const to = from + drag.duration;
    const total = totalColumnWeight > 0 ? totalColumnWeight : 1;
    let offset = 0;
    for (let index = 0; index < drag.target.column; index += 1) {
      offset += columnWeights[index] ?? 1;
    }
    const widthWeight = columnWeights[drag.target.column] ?? 1;
    return {
      top: y(from) + 1,
      height: Math.round(drag.duration * ppm) - 2,
      column: drag.target.column,
      leftPct: (offset / total) * 100,
      widthPct: (widthWeight / total) * 100,
      from,
      range: cardRange(from, to),
      verdict: drag.verdict,
      message: drag.message,
    };
  });

  const showNow = $derived(
    nowMinutes !== null && nowMinutes >= range.from && nowMinutes <= range.to,
  );
  const nowLabel = $derived(nowMinutes === null ? '' : clock(nowMinutes));
</script>

<div class="scroller" class:dragging={ghost !== null} data-testid="grid-scroller" bind:this={scrollerElement} onscroll={() => (scrollTick += 1)}>
  <div class="inner" style:min-width="calc(56px + {Math.max(totalColumnWeight, 1)} * var(--col-min))">
    <div class="head">
      <div class="corner" role="note" aria-label="Clinician time: hygienist and dentist">
        <span class="key"><span class="swatch" style:background="var(--role-hygienist)"></span>Hyg</span>
        <span class="key"><span class="swatch" style:background="var(--role-dentist)"></span>Dent</span>
      </div>
      <div class="heads" style:grid-template-columns={gridTemplateColumns}>
        {#each columns as column, colIndex (column.key)}
          <div
            class="colhead"
            class:note-lane={!byProvider && column.kind === 'note_lane'}
            class:jump-col={jumpColumn === colIndex}
            data-testid={headerTestId}
            data-operatory-kind={byProvider ? undefined : column.kind}
            data-jump-col={jumpColumn === colIndex ? 'true' : undefined}
          >
            {#if byProvider}
              <span class="avatar" aria-hidden="true">{jumpColumn !== null ? String(colIndex + 1) : initials(column.name)}</span>
            {:else if column.number !== null}
              <span class="disc" aria-hidden="true">{column.number}</span>
            {/if}
            <span class="titles">
              <span class="title">{column.name}</span>
              <span class="sub">{column.sub}</span>
            </span>
            {#if column.clinicians.length > 0}
              <span class="who">
                {#each column.clinicians as person (person.providerId)}
                  <span class="clinician" data-role={person.role} data-testid="chair-clinician">{person.initials}</span>
                {/each}
              </span>
            {/if}
          </div>
        {/each}
      </div>
    </div>

    <div class="body" style:height="{height}px">
      <div class="ruler">
        <div
          class="ticks"
          aria-hidden="true"
          style:background-image="repeating-linear-gradient(to bottom, #cdd2dc 0, #cdd2dc 1px, transparent 1px, transparent {10 * ppm}px)"
        ></div>
        {#each hours as minute (minute)}
          <span class="mono hour" style:top="{Math.max(y(minute) - 7, 2)}px">{hourLabel(minute)}</span>
        {/each}
        {#if showNow && nowMinutes !== null}
          <span class="mono nowpill" data-testid="now-pill" style:top="{y(nowMinutes) - 9}px">{nowLabel}</span>
        {/if}
      </div>

      <div class="cols" style:grid-template-columns={gridTemplateColumns} bind:this={colsElement}>
        {#each lines as line (line.minute)}
          <div class="line" class:strong={line.strong} aria-hidden="true" style:top="{y(line.minute)}px"></div>
        {/each}

        {#each columns as column, colIndex (column.key)}
          <div
            class="col"
            class:note-lane={!byProvider && column.kind === 'note_lane'}
            class:jump-col={jumpColumn === colIndex}
            data-testid={columnTestId}
            data-operatory-kind={byProvider ? undefined : column.kind}
            data-jump-col={jumpColumn === colIndex ? 'true' : undefined}
          >
            {#each column.availability as span (span.from)}
              <div
                class="open"
                data-testid="availability-band"
                aria-hidden="true"
                style:top="{y(span.from)}px"
                style:height="{Math.round((span.to - span.from) * ppm)}px"
              ></div>
            {/each}

            {#each column.zones as entry (entry.zone.appointment_type_id + entry.zone.starts_local)}
              {@const color = entry.tint?.ink ?? 'var(--accent)'}
              {#each entry.stretches as stretch (stretch.from)}
                <div
                  class="watermark"
                  aria-hidden="true"
                  style:top="{y(stretch.from)}px"
                  style:height="{Math.round((stretch.to - stretch.from) * ppm)}px"
                  style:color={color}
                >{entry.zone.appointment_type_name}</div>
              {/each}
              <div class="zoneline" data-testid="zone-line" aria-hidden="true" style:top="{y(entry.span.from) - 1}px" style:background={color}></div>
              <div class="zoneline" data-testid="zone-line" aria-hidden="true" style:top="{y(entry.span.to) - 1}px" style:background={color}></div>
              <span class="zonelabel" aria-hidden="true" style:top="{y(entry.span.from) - 18}px" style:border-color={color} style:color={color}>
                {entry.zone.appointment_type_name} from {clock(entry.span.from)}
              </span>
              <span class="zonelabel" aria-hidden="true" style:top="{y(entry.span.to) + 3}px" style:border-color={color} style:color={color}>
                ends {clock(entry.span.to)}
              </span>
            {/each}

            {#each column.blockouts as blockout}
              {@const from = minutesOfDay(book.date, blockout.starts_local)}
              {@const to = minutesOfDay(book.date, blockout.ends_local)}
              <div
                class="blockout hatch"
                data-testid="blockout"
                role="img"
                aria-label="Blocked {longRange(from, to)}"
                style:top="{y(from) + 1}px"
                style:height="{Math.round((to - from) * ppm) - 2}px"
              >
                <span class="blocklabel">Blocked</span>
                <span class="mono blocktime">{clock(from)}–{clock(to)}</span>
              </div>
            {/each}

            {#each column.gaps as gap (`${gap.operatoryId}:${gap.startsLocal}:${gap.endsLocal}`)}
              {@const from = minutesOfDay(book.date, gap.startsLocal)}
              {@const to = minutesOfDay(book.date, gap.endsLocal)}
              <div
                class="opening"
                data-testid="opening-gap"
                aria-hidden="true"
                style:top="{y(from)}px"
                style:height="{Math.max(Math.round((to - from) * ppm), 0)}px"
              ></div>
            {/each}

            {#each column.cards as card (card.appointment_id)}
              {@const providerId = byProvider ? column.key : null}
              {@const placed = providerId === null ? null : clinicianPlacement(book.date, card, providerId)}
              {@const span = placed ?? appointmentSpan(book, card)}
              {@const lanes = share(card, column.cards, providerId)}
              <Card
                {card}
                from={span.from}
                to={span.to}
                top={y(span.from) + 1}
                height={Math.round((span.to - span.from) * ppm) - 2}
                placedStart={placed?.startsLocal}
                placedEnd={placed?.endsLocal}
                examInsideHygiene={providerId !== null && hygieneExamBlock(card, providerId)}
                noteLane={!byProvider && column.kind === 'note_lane'}
                {privacy}
                selected={selectedId === card.appointment_id}
                current={currentPatientId === card.patient_id}
                outside={outsideZone(book, card)}
                lane={lanes.lane}
                shareCount={lanes.lanes}
                {now}
                {onselect}
                dimmed={dimmed.has(card.appointment_id)}
                jumpBadge={jumpColumn === colIndex ? (jumpBadges.get(card.appointment_id) ?? null) : null}
                nameMatch={matchedIds.has(card.appointment_id)}
                activeMatch={activeMatchId === card.appointment_id}
                movable={canMove && !byProvider && card.allowed_actions.includes('reschedule') && onmove !== undefined}
                dragging={drag?.active === true && drag.card.appointment_id === card.appointment_id}
                ongrab={grab}
              />
            {/each}
          </div>
        {/each}

        {#if ghost}
          <div
            class="ghost"
            class:conflict={ghost.verdict === 'conflict'}
            data-testid="drag-ghost"
            data-verdict={ghost.verdict}
            data-from={ghost.from}
            title={ghost.message}
            style:top="{ghost.top}px"
            style:height="{ghost.height}px"
            style:left="calc({ghost.leftPct}% + 4px)"
            style:width="calc({ghost.widthPct}% - 8px)"
          >
            <span class="mono ghosttime">{ghost.range}</span>
            {#if ghost.verdict === 'conflict'}
              <span class="ghostflag">Conflict</span>
              <span class="ghostreason" role="status" data-testid="drag-reason">{ghost.message}</span>
            {/if}
          </div>
        {/if}

        {#if book.open_hours === null}
          <div class="closed-layer">
            <div class="closed-viewport">
              <div class="closed" data-testid="closed-day" role="status">
                <svg class="closed-hanger" viewBox="0 0 140 42" width="140" height="42" aria-hidden="true">
                  <line x1="70" y1="7" x2="24" y2="36" />
                  <line x1="70" y1="7" x2="116" y2="36" />
                  <circle class="closed-pin" cx="70" cy="7" r="4.5" />
                  <circle class="closed-eyelet" cx="24" cy="36" r="2.75" />
                  <circle class="closed-eyelet" cx="116" cy="36" r="2.75" />
                </svg>
                <div class="closed-plaque">
                  <span class="closed-word">Closed</span>
                </div>
              </div>
            </div>
          </div>
        {/if}

        {#if showNow && nowMinutes !== null}
          <div class="nowline" data-testid="now-line" aria-hidden="true" style:top="{y(nowMinutes)}px"></div>
          <div class="nowdot" aria-hidden="true" style:top="{y(nowMinutes) - 4}px"></div>
        {/if}
      </div>
    </div>
  </div>
</div>

<style>
  .scroller {
    --col-min: 140px;
    position: absolute;
    inset: 0;
    overflow: auto;
    container-type: size;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .scroller.dragging {
    user-select: none;
    cursor: grabbing;
  }

  .inner {
    position: relative;
  }

  @media (max-width: 900px) {
    .scroller {
      --col-min: 240px;
    }
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 20;
    display: flex;
    height: 56px;
    background: var(--surface);
    border-bottom: 1px solid var(--hairline);
  }

  .corner {
    position: sticky;
    left: 0;
    z-index: 21;
    flex: none;
    width: 56px;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    padding-left: 8px;
    background: var(--surface);
    border-right: 1px solid var(--hairline);
    font-size: 11px;
    color: var(--secondary);
  }

  .corner .key {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .corner .swatch {
    width: 4px;
    height: 11px;
    border-radius: 2px;
  }

  .heads {
    flex: 1;
    display: grid;
    min-width: 0;
  }

  .colhead {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 10px;
    border-right: 1px solid var(--hairline);
  }

  .colhead.note-lane {
    background: var(--done-fill);
    padding: 0 8px;
    gap: 4px;
  }

  .colhead.note-lane .title {
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  .colhead.note-lane .sub {
    color: var(--muted);
  }

  .avatar,
  .disc {
    flex: none;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border-radius: 50%;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.02em;
  }

  .who {
    margin-left: auto;
    display: inline-flex;
    flex: none;
  }

  .clinician {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    margin-left: -4px;
    border: 2px solid var(--surface);
    border-radius: 50%;
    font-size: 11px;
    font-weight: 700;
  }

  .clinician:first-child {
    margin-left: 0;
  }

  .clinician[data-role='hygienist'] {
    background: color-mix(in srgb, var(--role-hygienist) 16%, var(--surface));
    color: var(--role-hygienist);
  }

  .clinician[data-role='dentist'] {
    background: color-mix(in srgb, var(--role-dentist) 14%, var(--surface));
    color: var(--role-dentist);
  }

  .titles {
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .title,
  .sub {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title {
    font-weight: 600;
    font-size: 13px;
    line-height: 17px;
  }

  .sub {
    font-size: 11px;
    line-height: 15px;
    color: var(--muted);
  }

  .body {
    position: relative;
    display: flex;
  }

  .ruler {
    position: sticky;
    left: 0;
    z-index: 10;
    flex: none;
    width: 56px;
    background: var(--surface);
    border-right: 1px solid var(--hairline);
  }

  .ticks {
    position: absolute;
    right: 0;
    top: 0;
    bottom: 0;
    width: 5px;
  }

  .hour {
    position: absolute;
    left: 8px;
    font-size: 10.5px;
    line-height: 14px;
    color: var(--muted);
    white-space: nowrap;
  }

  .nowpill {
    position: absolute;
    right: 7px;
    z-index: 3;
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 5px;
    border-radius: 5px;
    background: var(--now);
    color: #ffffff;
    font-size: 10.5px;
    font-weight: 600;
  }

  .cols {
    position: relative;
    isolation: isolate;
    flex: 1;
    min-width: 0;
    display: grid;
  }

  .col {
    position: relative;
    min-width: 0;
    background-color: var(--chip-bg);
    border-right: 1px solid var(--hairline);
  }

  .col.note-lane {
    background-color: var(--ground);
  }

  .col.note-lane .open {
    background: var(--ground);
  }

  .open {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 0;
    background: var(--surface);
  }

  .line {
    position: absolute;
    left: 0;
    right: 0;
    height: 1px;
    background: #f0f1f4;
    z-index: 1;
    pointer-events: none;
  }

  .line.strong {
    background: #e0e3ea;
  }

  .zoneline {
    position: absolute;
    left: 0;
    right: 0;
    height: 1.5px;
    z-index: 2;
    pointer-events: none;
  }

  .zonelabel {
    position: absolute;
    right: 6px;
    z-index: 7;
    padding: 0 6px;
    border: 1px solid;
    border-radius: 999px;
    background: var(--surface);
    font-size: 10.5px;
    font-weight: 600;
    line-height: 15px;
    white-space: nowrap;
    pointer-events: none;
  }

  .watermark {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 13px;
    font-weight: 600;
    opacity: 0.2;
    pointer-events: none;
  }

  .opening {
    position: absolute;
    left: 4px;
    right: 4px;
    z-index: 2;
    border-radius: var(--radius-card);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent-line);
    pointer-events: none;
  }

  .blockout {
    position: absolute;
    left: 4px;
    right: 4px;
    z-index: 2;
    padding: 4px 8px;
    overflow: hidden;
    border: 1px solid #d9dce3;
    border-radius: var(--radius-card);
    background-color: #eef0f4;
    color: var(--secondary);
    font-size: 11px;
    display: flex;
    gap: 6px;
    align-items: flex-start;
  }

  .blocklabel {
    font-weight: 600;
  }

  .blocktime {
    font-size: 11px;
  }

  .closed-layer {
    position: absolute;
    inset: 0;
    z-index: 2;
    pointer-events: none;
  }

  .closed-viewport {
    position: sticky;
    top: 56px;
    left: 56px;
    width: min(100%, calc(100cqw - 56px));
    height: min(100%, calc(100cqh - 56px));
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .closed {
    display: flex;
    flex-direction: column;
    align-items: center;
    transform: rotate(-5deg);
    transform-origin: 50% 7px;
  }

  .closed-hanger {
    display: block;
    position: relative;
    z-index: 1;
    margin-bottom: -18px;
    overflow: visible;
  }

  .closed-hanger line {
    stroke: var(--muted);
    stroke-width: 1.75;
    stroke-linecap: round;
  }

  .closed-pin {
    fill: var(--surface);
    stroke: var(--muted);
    stroke-width: 2;
  }

  .closed-eyelet {
    fill: var(--chip-bg);
    stroke: var(--muted);
    stroke-width: 1.75;
  }

  .closed-plaque {
    padding: 24px 44px 20px;
    border: 2px solid var(--muted);
    border-radius: var(--radius-panel);
    background: var(--surface);
    box-shadow:
      inset 0 0 0 4px var(--surface),
      inset 0 0 0 5px var(--chip-border),
      0 10px 24px color-mix(in srgb, var(--ink) 10%, transparent),
      var(--shadow);
  }

  .closed-word {
    display: block;
    font-size: calc(var(--text-fig) * 1.45);
    font-weight: 700;
    line-height: 1.1;
    letter-spacing: 0.14em;
    text-indent: 0.14em;
    text-transform: uppercase;
    color: var(--secondary);
  }

  .ghost {
    position: absolute;
    z-index: 12;
    box-sizing: border-box;
    padding: 4px 8px;
    display: flex;
    gap: 8px;
    align-items: flex-start;
    border: 2px dashed var(--accent);
    border-radius: var(--radius-card);
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-size: 11px;
    pointer-events: none;
  }

  .ghost.conflict {
    border-color: var(--warn-ink);
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .ghostreason {
    position: absolute;
    left: 0;
    top: calc(100% + 4px);
    max-width: 100%;
    padding: 2px 8px;
    border: 1px solid var(--warn-ink);
    border-radius: 999px;
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-size: 11px;
    font-weight: 600;
    line-height: 15px;
  }

  .ghostflag {
    font-weight: 700;
  }

  .nowline {
    position: absolute;
    left: 0;
    right: 0;
    height: 0;
    border-top: 2px solid var(--now);
    box-shadow: 0 0 0 1px rgba(229, 22, 29, 0.15);
    z-index: 9;
    pointer-events: none;
  }

  .nowdot {
    position: absolute;
    left: -4px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--now);
    z-index: 9;
    pointer-events: none;
  }

  .colhead.jump-col {
    background: var(--accent-soft);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .colhead.jump-col .disc,
  .colhead.jump-col .avatar {
    background: var(--accent);
    color: var(--surface);
  }

  .col.jump-col {
    background: var(--accent-soft);
  }
</style>
