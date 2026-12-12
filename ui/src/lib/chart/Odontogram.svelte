<script lang="ts">
  import type { ChartEntryPayload, ChartStatePayload, LegendPayload } from '../api/types';
  import { chartDrawing, type DrawnRegion, type DrawnSurface, type DrawnTooth } from './draw';
  import { FLAG_PATH, stateClass } from './chartStates';
  import { entryIdsForGlyph } from './glyphEntry';
  import {
    chartHeight,
    chartTop,
    CHART_W,
    COL_W,
    SIDE_TRIM,
    VIEW_W,
    LOWER_Y,
    PAD_X,
    TOOTH_W,
    UPPER_Y,
    chipFrame,
    chipFrames,
    columnX,
    crownMidY,
    labelLocal,
    midlineEnds,
    orientationY,
    poseShift,
    regionBarY,
    regionLabelY,
    stackHeight,
    isPrimaryDesignation,
    PRIMARY_SCALE,
    toothArt,
    type SurfaceSlot,
    type ToothArt,
  } from './geometry';

  type Props = {
    state: ChartStatePayload;
    entries: readonly ChartEntryPayload[];
    selectedEntryId?: string | null;
    selected: readonly string[];
    showPrimary?: boolean;
    muted?: boolean;
    ontooth: (tooth: string, event: MouseEvent | KeyboardEvent) => void;
    oncontext: (tooth: string, event: MouseEvent) => void;
    onglyph: (glyphId: string, event: MouseEvent) => void;
    onglyphcontext: (glyphId: string, event: MouseEvent) => void;
  };

  let {
    state,
    entries,
    selectedEntryId = null,
    selected,
    showPrimary = false,
    muted = false,
    ontooth,
    oncontext,
    onglyph,
    onglyphcontext,
  }: Props = $props();

  function onToothClick(id: string, event: MouseEvent | KeyboardEvent) {
    if (event instanceof MouseEvent && event.button !== 0) return;
    ontooth(id, event);
  }

  function soleEntry(glyphId: string): string | undefined {
    const ids = entryIdsForGlyph(state, entries, glyphId);
    return ids.length === 1 ? ids[0] : undefined;
  }

  function glyphChosen(glyphId: string): boolean {
    if (selectedEntryId === null) return false;
    return entryIdsForGlyph(state, entries, glyphId).includes(selectedEntryId);
  }

  function cover(node: SVGGElement, glyphId: string) {
    let current = glyphId;
    let rect: SVGRectElement | null = null;
    try {
      const box = node.getBBox();
      if (box.width > 0 || box.height > 0) {
        const width = Math.max(box.width, 8);
        const height = Math.max(box.height, 8);
        rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
        rect.setAttribute('class', 'glyph-hit');
        rect.setAttribute('x', String(box.x - (width - box.width) / 2));
        rect.setAttribute('y', String(box.y - (height - box.height) / 2));
        rect.setAttribute('width', String(width));
        rect.setAttribute('height', String(height));
        node.prepend(rect);
      }
    } catch {
      rect = null;
    }
    const onClick = (event: MouseEvent) => {
      if (event.button !== 0) return;
      event.stopPropagation();
      onglyph(current, event);
    };
    const onMenu = (event: MouseEvent) => {
      event.preventDefault();
      event.stopPropagation();
      onglyphcontext(current, event);
    };
    node.addEventListener('click', onClick);
    node.addEventListener('contextmenu', onMenu);
    return {
      update(next: string) {
        current = next;
      },
      destroy() {
        node.removeEventListener('click', onClick);
        node.removeEventListener('contextmenu', onMenu);
        rect?.remove();
      },
    };
  }

  const drawing = $derived(chartDrawing(state, selected, showPrimary));
  const height = $derived(chartHeight(drawing.regions));
  const top = $derived(chartTop(drawing.regions));
  const chip = chipFrame();
  const chipFrameById = $derived.by(() => {
    const frames = chipFrames(drawing.regions);
    const map = new Map<string, { x: number; y: number; width: number; height: number }>();
    let chipIndex = 0;
    for (const region of drawing.regions) {
      if (region.place !== 'chip') continue;
      const frame = frames[chipIndex];
      if (frame) map.set(region.testId, frame);
      chipIndex += 1;
    }
    return map;
  });
  const sideY = orientationY();
  const midline = midlineEnds();
  const SURFACE_ORDER: SurfaceSlot[] = ['B', 'F', 'M', 'D', 'O', 'I', 'L'];

  function fitLabel(text: string, maxPx: number): string {
    const maxChars = Math.max(6, Math.floor(maxPx / 5.4));
    if (text.length <= maxChars) return text;
    return `${text.slice(0, maxChars - 1).trimEnd()}…`;
  }

  function paintClass(legend: LegendPayload, shade: string, kind: string): string {
    const missing = kind === 'missing' ? 'kind-missing' : '';
    return `${stateClass(legend)} shade-${shade} ${missing}`.trim();
  }

  function paintedSurfaces(tooth: DrawnTooth): DrawnSurface[] {
    return [...tooth.surfaces].sort(
      (left, right) => SURFACE_ORDER.indexOf(left.slot) - SURFACE_ORDER.indexOf(right.slot),
    );
  }

  const PRIMARY_LIFT = 16;

  function toothTransform(tooth: DrawnTooth): string {
    const primary = isPrimaryDesignation(tooth.id);
    const shift = tooth.place.supernumerary ? tooth.place.outward * 22 : 0;
    const lift = primary ? (tooth.place.arch === 'upper' ? -PRIMARY_LIFT : PRIMARY_LIFT) : 0;
    const x = columnX(tooth.place.column) + shift;
    const y = (tooth.place.arch === 'upper' ? UPPER_Y : LOWER_Y) + lift;
    if (!primary && !tooth.place.supernumerary) return `translate(${x} ${y})`;
    const cx = TOOTH_W / 2;
    const cy = stackHeight() / 2;
    const scale = primary ? PRIMARY_SCALE : 0.62;
    return `translate(${x + cx} ${y + cy}) scale(${scale}) translate(${-cx} ${-cy})`;
  }

  function bracketPath(region: DrawnRegion): string {
    const x1 = columnX(region.fromColumn) - 6;
    const x2 = columnX(region.toColumn) + TOOTH_W + 6;
    const place = region.place === 'under' ? 'under' : 'over';
    const y = regionBarY(place, region.lift);
    if (place === 'over') return `M ${x1} ${y + 8} L ${x1} ${y} L ${x2} ${y} L ${x2} ${y + 8}`;
    return `M ${x1} ${y - 8} L ${x1} ${y} L ${x2} ${y} L ${x2} ${y - 8}`;
  }

  function labelX(region: DrawnRegion): number {
    return (columnX(region.fromColumn) + columnX(region.toColumn) + TOOTH_W) / 2;
  }

  function labelY(region: DrawnRegion): number {
    const place = region.place === 'under' ? 'under' : 'over';
    return regionLabelY(place, region.lift);
  }

  const FLAG_SCALE = 0.7;
  const FLAG_BESIDE_NUMBER = 13;
  const FLAG_ABOVE_NUMBER = 14;
  const FLAG_BESIDE_REGION_END = 16;
  const FLAG_ABOVE_REGION_LABEL = 11;

  function regionFlagTransform(region: DrawnRegion): string {
    if (region.place === 'chip') {
      const frame = chipFrameById.get(region.testId) ?? chip;
      return `translate(${frame.x + frame.width - 20} ${frame.y + 3}) scale(${FLAG_SCALE})`;
    }
    const x = columnX(region.toColumn) + TOOTH_W + 6 - FLAG_BESIDE_REGION_END;
    return `translate(${x} ${labelY(region) - FLAG_ABOVE_REGION_LABEL}) scale(${FLAG_SCALE})`;
  }

  function artOf(tooth: DrawnTooth): ToothArt | null {
    return toothArt(tooth.id, tooth.parent);
  }
</script>

<svg
  class="chart"
  class:is-muted={muted}
  data-testid="odontogram"
  data-readonly={muted ? 'true' : 'false'}
  viewBox="{SIDE_TRIM} {top} {VIEW_W} {height - top}"
  preserveAspectRatio="xMinYMid meet"
  role="img"
  aria-label="Odontogram"
>
  <rect class="stage" x={SIDE_TRIM} y={top} width={VIEW_W} height={height - top}></rect>
  <text class="side" x={PAD_X} y={sideY}>PATIENT RIGHT</text>
  <text class="side" x={CHART_W - PAD_X} y={sideY} text-anchor="end">PATIENT LEFT</text>
  <line class="midline" x1={midline.x} y1={midline.y1} x2={midline.x} y2={midline.y2}></line>

  {#each drawing.regions as region (region.testId)}
    {#if region.place === 'chip'}
      {@const frame = chipFrameById.get(region.testId) ?? chip}
      {@const labelMaxPx = frame.width - (region.referred ? 28 : 16)}
      <g data-testid={region.testId} class={paintClass(region.legend, region.shade, 'region')} stroke-dasharray={region.dash}>
        <rect class="chip" x={frame.x} y={frame.y} width={frame.width} height={frame.height} rx="11"></rect>
        <text class="label" x={frame.x + (frame.width - (region.referred ? 12 : 0)) / 2} y={frame.y + 15} text-anchor="middle">
          {fitLabel(region.label, labelMaxPx)}
        </text>
        <title>{region.code === region.label ? region.label : `${region.code} · ${region.label}`}</title>
      </g>
    {:else}
      {@const bracketPx = (region.toColumn - region.fromColumn + 1) * COL_W - (region.referred ? 24 : 8)}
      <g data-testid={region.testId} class={paintClass(region.legend, region.shade, 'region')} stroke-dasharray={region.dash}>
        <path class="bracket" d={bracketPath(region)}></path>
        <text class="label" x={labelX(region)} y={labelY(region)} text-anchor="middle">{fitLabel(region.label, bracketPx)}</text>
        <title>{region.code === region.label ? region.label : `${region.code} · ${region.label}`}</title>
      </g>
    {/if}
    {#if region.referred}
      <g class="referred-flag" data-testid={`referred-flag-${region.testId}`}>
        <path d={FLAG_PATH} transform={regionFlagTransform(region)}></path>
        <title>Referred</title>
      </g>
    {/if}
  {/each}

  {#each drawing.teeth as tooth (tooth.id)}
    {@const art = artOf(tooth)}
    {@const labels = labelLocal(tooth.place.arch)}
    {@const shown = tooth.tags.slice(0, 2)}
    <g
      data-testid={`tooth-${tooth.id}`}
      role="button"
      tabindex="-1"
      aria-label={`Tooth ${tooth.id}`}
      aria-pressed={tooth.selected}
      class:is-selected={tooth.selected}
      transform={toothTransform(tooth)}
      onclick={(event) => onToothClick(tooth.id, event)}
      oncontextmenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
        oncontext(tooth.id, event);
      }}
      onkeydown={(event) => {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        event.preventDefault();
        onToothClick(tooth.id, event);
      }}
    >
      {#if tooth.selected}
        <rect class="ring" x="-3" y="-3" width={TOOTH_W + 6} height={stackHeight() + 6} rx="7"></rect>
      {/if}
      <rect class="hit" width={TOOTH_W} height={stackHeight()}></rect>
      {#each tooth.glyphs.filter((item) => item.kind === 'unerupted' || item.kind === 'impacted') as item (item.testId)}
        <g
          use:cover={item.testId}
          class="target {paintClass(item.legend, item.shade, item.kind)}"
          data-testid={item.testId}
          data-kind={item.kind}
          data-legend={item.legend}
          data-shade={item.shade}
          data-entry={soleEntry(item.testId)}
          data-selected={glyphChosen(item.testId) ? 'true' : 'false'}
          stroke-dasharray={item.dash}
        >
          {#if art}
            <path class="mark" d={art.gum}></path>
          {/if}
        </g>
      {/each}
      {#if art}
        <g transform={poseShift(tooth.place.arch, tooth.pose)}>
          <g data-view="facial" class:ghost={tooth.ghost}>
            {#if !tooth.hideRoots}
              {#each art.roots as root, index (index)}
                <path class="root" d={root}></path>
              {/each}
            {/if}
            <path class="crown" d={art.crown}></path>
            {#if art.facialGrooves}
              <path class="groove" d={art.facialGrooves}></path>
            {/if}
            <path class="crown-line" d={art.crown}></path>
          </g>
          <g data-view="occlusal" class:ghost={tooth.ghost}>
            <path class="occ" d={art.occlusal}></path>
            {#if art.occlusalGrooves}
              <path class="groove" d={art.occlusalGrooves}></path>
            {/if}
            <path class="occ-line" d={art.occlusal}></path>
          </g>
          {#each paintedSurfaces(tooth) as surface (surface.testId)}
            {@const slot = art.paint[surface.slot]}
            <g
              use:cover={surface.testId}
              class="target {paintClass(surface.legend, surface.shade, surface.kind)}"
              data-testid={surface.testId}
              data-kind={surface.kind}
              data-legend={surface.legend}
              data-shade={surface.shade}
              data-state={surface.legend}
              data-entry={soleEntry(surface.testId)}
              data-selected={glyphChosen(surface.testId) ? 'true' : 'false'}
              stroke-dasharray={surface.dash}
            >
              {#if slot.facial}
                <path class="filled" d={slot.facial}></path>
              {/if}
              {#if slot.occlusal}
                <path class="filled" d={slot.occlusal}></path>
              {/if}
            </g>
          {/each}
          {#each tooth.glyphs.filter((item) => item.kind !== 'unerupted' && item.kind !== 'impacted') as item (item.testId)}
            <g
              use:cover={item.testId}
              class="target {paintClass(item.legend, item.shade, item.kind)}"
              data-testid={item.testId}
              data-kind={item.kind}
              data-legend={item.legend}
              data-shade={item.shade}
              data-entry={soleEntry(item.testId)}
              data-selected={glyphChosen(item.testId) ? 'true' : 'false'}
              stroke-dasharray={item.dash}
            >
              {#if item.kind === 'crown' || item.kind === 'bridge_retainer' || item.kind === 'pontic'}
                <path class="filled" d={art.crown}></path>
                <path class="filled" d={art.occlusal}></path>
              {:else if item.kind === 'veneer'}
                <path class="filled" d={art.veneer}></path>
              {:else if item.kind === 'root_canal'}
                <path class="mark" d={art.canals}></path>
              {:else if item.kind === 'post_core'}
                <path class="mark" d={art.post}></path>
              {:else if item.kind === 'implant'}
                <path class="filled" d={art.screw}></path>
                <path class="mark" d={art.screwThreads}></path>
              {:else if item.kind === 'periapical_lesion'}
                {#each art.apexes as apex, index (index)}
                  <circle cx={apex.x} cy={apex.y} r="5" class="filled"></circle>
                {/each}
              {:else if item.kind === 'fracture'}
                <path class="mark" d={art.fracture}></path>
              {:else if item.kind === 'extraction'}
                <path class="mark" d={art.facialCross}></path>
                <path class="mark" d={art.occlusalCross}></path>
              {:else if item.kind === 'missing'}
                <path class="mark" d={art.rootCross}></path>
              {/if}
            </g>
          {/each}
        </g>
      {/if}
      {#if tooth.ghost || tooth.tags.length > 0}
        {@const tagParts = [
          tooth.ghost ? 'MISS' : '',
          ...shown.map((tag) => tag.text),
          tooth.tags.length > 2 ? '+' : '',
        ].filter(Boolean)}
        {@const tagLine = tagParts.join(' ')}
        <text
          class="tags"
          x={TOOTH_W / 2}
          y={labels.tag}
          textLength={tagLine.length > 9 ? TOOTH_W - 4 : undefined}
          lengthAdjust={tagLine.length > 9 ? 'spacingAndGlyphs' : undefined}
        >
          {#if tooth.ghost}<tspan>MISS</tspan>{/if}{#each shown as tag, index (`${tag.text}~${tag.legend}`)}{#if tooth.ghost || index > 0}{' '}{/if}<tspan>{tag.text}</tspan>{/each}{#if tooth.tags.length > 2}{' +'}{/if}
        </text>
      {/if}
      <g
        class="tooth-number"
        class:is-selected={tooth.selected}
        data-testid={`tooth-number-${tooth.id}`}
        data-selected={tooth.selected ? 'true' : 'false'}
      >
        <rect class="nchip" x={TOOTH_W / 2 - 11} y={labels.number - 12} width="22" height="16" rx="8"></rect>
        <text class="num" x={TOOTH_W / 2} y={labels.number}>{tooth.id}</text>
      </g>
      {#if tooth.referred}
        <g class="referred-flag" data-testid={`referred-flag-${tooth.id}`}>
          <path
            d={FLAG_PATH}
            transform={`translate(${TOOTH_W / 2 + FLAG_BESIDE_NUMBER} ${labels.number - FLAG_ABOVE_NUMBER}) scale(${FLAG_SCALE})`}
          ></path>
          <title>Referred</title>
        </g>
      {/if}
    </g>
  {/each}

  {#each drawing.bridges as bridge (bridge.testId)}
    <path
      data-testid={bridge.testId}
      data-legend={bridge.legend}
      data-shade={bridge.shade}
      d={`M ${columnX(bridge.fromColumn) + TOOTH_W / 2} ${crownMidY(bridge.arch)} L ${columnX(bridge.toColumn) + TOOTH_W / 2} ${crownMidY(bridge.arch)}`}
      class="bridge {paintClass(bridge.legend, bridge.shade, 'bridge')}"
      stroke-dasharray={bridge.dash}
    ></path>
  {/each}
</svg>

<style>
  .chart {
    width: 100%;
    height: auto;
    display: block;
  }

  .stage {
    fill: var(--stage);
    stroke: none;
    pointer-events: none;
  }

  .side {
    fill: var(--muted);
    stroke: none;
    font-size: 9.5px;
    letter-spacing: 0.04em;
    pointer-events: none;
  }

  .midline {
    stroke: var(--ghost);
    stroke-width: 1;
    stroke-dasharray: 4 4;
    pointer-events: none;
  }

  .root {
    fill: var(--root);
    stroke: var(--tooth-line);
    stroke-width: 1;
    stroke-linejoin: round;
  }

  .crown,
  .occ {
    fill: var(--tooth);
    stroke: none;
  }

  .crown-line,
  .occ-line {
    fill: none;
    stroke: var(--tooth-line);
    stroke-width: 1.2;
    stroke-linejoin: round;
  }

  .groove {
    fill: none;
    stroke: var(--groove);
    stroke-width: 1;
    pointer-events: none;
  }

  .ghost {
    opacity: 0.3;
  }

  .referred-flag {
    pointer-events: none;
  }

  .referred-flag path {
    fill: none;
    stroke: var(--planned-ink);
    stroke-width: 1.2;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  .hit {
    fill: transparent;
    cursor: pointer;
  }

  .target {
    cursor: pointer;
  }

  :global(.glyph-hit) {
    fill: transparent;
    stroke: none;
    pointer-events: all;
  }

  .ring {
    fill: none;
    stroke: var(--accent);
    stroke-width: 1.5;
    pointer-events: none;
  }

  .kind-missing {
    --line: var(--ghost);
  }

  .shade-dark {
    opacity: 1;
  }

  .shade-base {
    opacity: 0.85;
  }

  .shade-light {
    opacity: 0.62;
  }

  .mark,
  .bracket,
  .bridge {
    fill: none;
    stroke: var(--line);
    stroke-width: 1.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .bridge {
    stroke-width: 1.6;
  }

  .target[data-selected='true'] .mark,
  .target[data-selected='true'] .filled {
    stroke: var(--accent);
    stroke-width: 2;
  }

  .label {
    fill: var(--ink);
    stroke: none;
    font-size: 9px;
    font-family: var(--font-ui);
  }

  .chip {
    fill: var(--surface);
    stroke: var(--line);
    stroke-width: 1.2;
  }

  .nchip {
    fill: transparent;
    stroke: none;
  }

  .num {
    fill: var(--secondary);
    stroke: none;
    font-size: 11px;
    text-anchor: middle;
  }

  .tooth-number.is-selected .nchip {
    fill: var(--accent);
  }

  .tooth-number.is-selected .num {
    fill: #ffffff;
    font-weight: 700;
  }

  .tags {
    font: 600 8.5px var(--font-mono);
    text-anchor: middle;
    fill: var(--secondary);
    stroke: none;
    pointer-events: none;
  }

  .is-muted {
    opacity: 0.48;
  }
</style>
