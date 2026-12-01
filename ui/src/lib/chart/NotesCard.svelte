<script lang="ts">
  import type { ChartEntryPayload, ChartNotePayload, NoteRevisionPayload } from '../api/types';
  import { localDateTime } from '../time';
  import { correctionReason, earlierRevisions, notesAsStood, notesCountText, procedureLabels, recentNotes, signedText } from './notesCard';

  type Props = {
    notes: ChartNotePayload[];
    entries: ChartEntryPayload[];
    timeZone: string;
    viewedDay?: string | null;
  };

  let { notes, entries, timeZone, viewedDay = null }: Props = $props();

  const stood = $derived(notesAsStood(notes, viewedDay, timeZone));
  const shown = $derived(recentNotes(stood));

  function revisionText(revision: NoteRevisionPayload): string {
    const reason = revision.reason === null ? '' : ` · Reason: ${revision.reason}`;
    return `${revision.author_name} · ${localDateTime(timeZone, revision.recorded_at)}${reason} · ${signedText(revision.signed, timeZone)}`;
  }
</script>

<section class="panel-card notes" data-testid="notes-card" aria-labelledby="notes-title">
  <div class="head">
    <h2 class="panel-title" id="notes-title">Last notes</h2>
    {#if stood.length > 0}
      <span class="more" data-testid="notes-more">{notesCountText(stood.length)}</span>
    {/if}
  </div>
  {#if stood.length === 0}
    <p class="empty" data-testid="notes-empty">No notes recorded.</p>
  {:else}
    <div class="list">
      {#each shown as note (note.id)}
        {@const earlier = earlierRevisions(note)}
        {@const procedures = procedureLabels(note.procedure_ids, entries)}
        {@const reason = correctionReason(note)}
        <article class="note" data-testid="note" data-note-id={note.id} data-signed={note.signed !== null}>
          <div class="meta-row">
            <span class="author" data-testid="note-author">{localDateTime(timeZone, note.recorded_at)} · {note.author_name}</span>
            {#if note.signed === null}
              <span class="pill signed" data-kind="warning" data-testid="note-signed">{signedText(note.signed, timeZone)}</span>
            {/if}
          </div>
          <p class="text" data-testid="note-text">{note.body}</p>
          <p class="details">
            {#if note.signed !== null}<span class="signer" data-kind="status" data-testid="note-signed">{signedText(note.signed, timeZone)}</span>{/if}
            {#if note.provider_name !== null}<span data-testid="note-provider">Provider {note.provider_name}</span>{/if}
            {#if note.teeth.length > 0}<span data-testid="note-teeth">Teeth {note.teeth.join(', ')}</span>{/if}
            {#if procedures.length > 0}<span data-testid="note-procedures">Completed that day: {procedures.join(', ')}</span>{/if}
            {#if reason !== null}<span data-testid="note-reason">Correction reason: {reason}</span>{/if}
          </p>
          {#if earlier.length > 0}
            <details class="earlier">
              <summary>{earlier.length === 1 ? '1 earlier version' : `${earlier.length} earlier versions`}</summary>
              <ol data-testid="note-revisions">
                {#each earlier as revision (revision.event_id)}
                  <li data-testid="note-revision">
                    <span class="text" data-testid="note-revision-text">{revision.body}</span>
                    <span class="revision-meta" data-testid="note-revision-meta">{revisionText(revision)}</span>
                  </li>
                {/each}
              </ol>
            </details>
          {/if}
        </article>
      {/each}
    </div>
  {/if}
</section>

<style>
  .notes {
    padding: 10px var(--space-3);
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-1);
  }

  .head .panel-title {
    margin: 0;
  }

  .more {
    color: var(--muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .list {
    flex: 1 1 auto;
    min-height: 0;
    overflow: auto;
  }

  .note + .note {
    margin-top: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
  }

  .meta-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
    min-width: 0;
  }

  .author {
    min-width: 0;
    overflow-wrap: anywhere;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .signed {
    flex: none;
    height: 20px;
    padding: 0 8px;
    font-size: var(--text-xs);
  }

  .text {
    margin: 2px 0 0;
    line-height: 18px;
    white-space: pre-line;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }

  .details {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    column-gap: var(--space-2);
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 16px;
  }

  .details:empty {
    display: none;
  }

  .details span + span::before {
    content: '·';
    margin-right: var(--space-2);
  }

  .earlier {
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 16px;
  }

  .earlier summary {
    cursor: pointer;
  }

  .earlier ol {
    margin: var(--space-1) 0 0;
    padding-left: 18px;
  }

  .earlier .text,
  .revision-meta {
    display: block;
  }

  .empty {
    margin: 0;
    color: var(--muted);
  }
</style>
