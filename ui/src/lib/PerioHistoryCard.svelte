<script lang="ts">
  import type {
    PerioExamSnapshotPayload,
    PerioExamVersionsPayload,
    PerioRevisionChangePayload,
    PerioSnapshotSitePayload,
    PerioSnapshotToothPayload,
  } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
  import { chartEntryStatusLabel, perioFieldLabel } from './labels';
  import { localDateOf } from './menu/notes';

  type Props = {
    patientName: string;
    timeZone: string;
    versions: PerioExamVersionsPayload;
    onclose: () => void;
  };

  let { patientName, timeZone, versions, onclose }: Props = $props();

  function formatInstant(iso: string): string {
    const day = localDateOf(timeZone, iso);
    const parsed = new Date(iso);
    if (Number.isNaN(parsed.getTime())) return iso;
    const time = new Intl.DateTimeFormat('en-US', {
      timeZone,
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false,
    }).format(parsed);
    return `${day} ${time}`;
  }

  function siteDepthLabel(site: PerioSnapshotSitePayload): string {
    if (site.under_threshold) return 'PD under threshold';
    if (site.depth_mm !== null) return `PD ${site.depth_mm} mm`;
    return 'PD unavailable';
  }

  function siteSummary(site: PerioSnapshotSitePayload): string {
    const parts = [siteDepthLabel(site)];
    if (site.recession_mm !== null) {
      const sign = site.recession_mm > 0 ? '+' : '';
      parts.push(`GM ${sign}${site.recession_mm} mm`);
    }
    if (site.cal_mm !== null) parts.push(`CAL ${site.cal_mm} mm`);
    if (site.bleeding) parts.push('BOP yes');
    if (site.suppuration) parts.push('suppuration yes');
    if (site.furcation !== null) parts.push(`furcation ${site.furcation}`);
    if (site.mgj_mm !== null) parts.push(`MGJ ${site.mgj_mm} mm`);
    if (site.mucogingival_defect) parts.push('MG defect yes');
    if (site.plaque) parts.push('plaque yes');
    if (site.calculus) parts.push('calculus yes');
    return parts.join(' · ');
  }

  function toothSummary(tooth: PerioSnapshotToothPayload): string {
    const parts: string[] = [];
    if (tooth.mobility !== null) parts.push(`mobility ${tooth.mobility}`);
    if (tooth.facial_max_recession_mm !== null) {
      const sign = tooth.facial_max_recession_mm > 0 ? '+' : '';
      parts.push(`facial max rec ${sign}${tooth.facial_max_recession_mm} mm (surface-level observation)`);
    }
    if (tooth.lingual_max_recession_mm !== null) {
      const sign = tooth.lingual_max_recession_mm > 0 ? '+' : '';
      parts.push(`lingual max rec ${sign}${tooth.lingual_max_recession_mm} mm (surface-level observation)`);
    }
    return parts.join(' · ');
  }

  function changeValue(field: string, value: string | null): string {
    if (value === null) return 'unavailable';
    if (field === 'depth_mm') return value === 'under' ? 'under threshold' : `${value} mm`;
    if (field === 'recession_mm' || field === 'mgj_mm') return `${value} mm`;
    return value;
  }

  function formatChange(change: PerioRevisionChangePayload): string {
    const place = change.site !== null ? `${change.tooth}/${change.site}` : `#${change.tooth}`;
    const before = changeValue(change.field, change.before);
    const after = changeValue(change.field, change.after);
    return `${place} ${perioFieldLabel(change.field)}: ${before} → ${after}`;
  }

  function snapshotStatusLabel(snapshot: PerioExamSnapshotPayload): string {
    if (snapshot.finished_at !== null) {
      return `Finished ${formatInstant(snapshot.finished_at)}`;
    }
    return chartEntryStatusLabel(snapshot.status);
  }
</script>

<OverlayCard
  testid="perio-history-card"
  ariaLabel="Periodontal exam version history"
  width="860px"
  layerPadding="5vh 16px 16px"
  panelPadding="0 20px 20px"
  panelMaxHeight="calc(100vh - 8vh - 16px)"
  {onclose}
>
  {#snippet heading()}
    <h2 data-testid="perio-history-title">
      Exam version history · {patientName || 'Patient'} · {versions.exam_on}
    </h2>
    <p class="muted" data-testid="perio-history-meta">
      Status: {snapshotStatusLabel(versions.current)}
      · {versions.revisions.length === 0 ? 'Original version' : `Revision ${versions.revision}`}
    </p>
  {/snippet}

    <section data-testid="perio-history-current">
      <h3>{versions.revisions.length > 0 ? 'Current amended version' : 'Current version'}</h3>
      {#if versions.current.sites.length === 0 && versions.current.teeth.length === 0}
        <p class="muted">No measured sites recorded.</p>
      {:else}
        <ul class="list">
          {#each versions.current.sites as site (`${site.tooth}:${site.site}`)}
            <li data-testid={`perio-history-current-site-${site.tooth}-${site.site}`}>
              <strong class="mono">{site.tooth}/{site.site}</strong>: {siteSummary(site)}
            </li>
          {/each}
          {#each versions.current.teeth as tooth (`m:${tooth.tooth}`)}
            <li data-testid={`perio-history-current-tooth-${tooth.tooth}`}>
              <strong class="mono">#{tooth.tooth}</strong>: {toothSummary(tooth)}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    {#if versions.original_finalized !== null}
      <section data-testid="perio-history-original">
        <h3>Original finalized version</h3>
        <p class="muted" data-testid="perio-history-original-meta">
          Finalized: {versions.original_finalized.finished_at ? formatInstant(versions.original_finalized.finished_at) : versions.exam_on}
        </p>
        {#if versions.original_finalized.sites.length === 0 && versions.original_finalized.teeth.length === 0}
          <p class="muted">No measured sites in original finalized version.</p>
        {:else}
          <ul class="list">
            {#each versions.original_finalized.sites as site (`orig:${site.tooth}:${site.site}`)}
              <li data-testid={`perio-history-original-site-${site.tooth}-${site.site}`}>
                <strong class="mono">{site.tooth}/{site.site}</strong>: {siteSummary(site)}
              </li>
            {/each}
            {#each versions.original_finalized.teeth as tooth (`orig-m:${tooth.tooth}`)}
              <li data-testid={`perio-history-original-tooth-${tooth.tooth}`}>
                <strong class="mono">#{tooth.tooth}</strong>: {toothSummary(tooth)}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}

    <section data-testid="perio-history-revisions">
      <h3>Revision log ({versions.revisions.length})</h3>
      {#if versions.revisions.length === 0}
        <p class="muted" data-testid="perio-history-revisions-empty">No revisions recorded for this exam.</p>
      {:else}
        <ul class="list">
          {#each versions.revisions as revision (revision.event_id)}
            <li data-testid="perio-history-revision-row" data-event-id={revision.event_id}>
              <div class="row-head">
                <strong data-field="actor">{revision.actor_name}</strong>
                <span class="muted mono" data-field="recorded-at">{formatInstant(revision.recorded_at)}</span>
                <span class="muted" data-field="reason">Reason: {revision.reason}</span>
              </div>
              <ul class="changes">
                {#each revision.changes as change, index (`${revision.event_id}:${index}`)}
                  <li class="tnum" data-testid="perio-history-change">{formatChange(change)}</li>
                {/each}
              </ul>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <div class="foot">
      <p class="keys muted">
        <kbd>Esc</kbd> Close
      </p>
    </div>
</OverlayCard>

<style>
  h3 {
    margin: 18px 0 6px;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
  }

  .list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .list > li {
    padding: 6px 0;
    border-bottom: 1px solid var(--hairline);
  }

  .row-head {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: baseline;
  }

  .changes {
    margin: 4px 0 0;
    padding-left: 16px;
  }

  .foot {
    margin-top: 16px;
    padding-top: 10px;
    border-top: 1px solid var(--hairline);
  }

  .keys {
    margin: 0;
  }
</style>
