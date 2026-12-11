<script lang="ts">
  import OverlayCard from './OverlayCard.svelte';
  import { auditTableLabel, integrationKindLabel } from './labels';
  import type { IntegrationPayload, OutboundMessagingStatusPayload } from './api/types';

  type Props = {
    integrations: readonly IntegrationPayload[];
    outboundMessaging?: OutboundMessagingStatusPayload | null;
    highlightedId: string | null;
    onclose: () => void;
    onhighlight: (id: string) => void;
    onrerun: (integration: IntegrationPayload) => void;
    ontogglepause: (integration: IntegrationPayload) => void;
    ontoggleoutboundpause?: (paused: boolean) => void;
    onexportdiagnostics?: () => void;
  };

  let {
    integrations,
    outboundMessaging = null,
    highlightedId,
    onclose,
    onhighlight,
    onrerun,
    ontogglepause,
    ontoggleoutboundpause,
    onexportdiagnostics,
  }: Props = $props();

  const selected = $derived(
    integrations.find((item) => item.id === highlightedId) ?? integrations[0] ?? null,
  );

  const STATUS_TEXT: Readonly<Record<string, string>> = {
    healthy: 'Healthy',
    failing: 'Failing',
    paused: 'Paused',
    pending: 'Pending',
    failed: 'Failed',
    synced: 'Synced',
  };

  function labelFor(code: string): string {
    return STATUS_TEXT[code] ?? code;
  }

  const failingCount = $derived(
    integrations.filter((item) => item.allowed_actions.includes('rerun')).length,
  );
</script>

<OverlayCard
  testid="integrations-card"
  ariaLabel="Integrations"
  width="1040px"
  layout="flex"
  layerPadding="8vh 16px 64px"
  {onclose}
>
  {#snippet heading()}
    <h2>Integrations</h2>
    <p class="muted" data-testid="integrations-summary">
      {integrations.length} configured · {failingCount} failing
    </p>
  {/snippet}
  {#snippet headerActions()}
    {#if onexportdiagnostics}
      <button
        type="button"
        class="action"
        data-testid="export-diagnostics-btn"
        onclick={onexportdiagnostics}
      >
        Export diagnostics
      </button>
    {/if}
  {/snippet}

    <div class="body-scroll">
      {#if outboundMessaging !== null}
        <section
          class="outbound-banner"
          class:paused={outboundMessaging.paused}
          data-testid="outbound-messaging-banner"
          data-paused={outboundMessaging.paused ? 'true' : 'false'}
          role={outboundMessaging.paused ? 'alert' : 'status'}
        >
          <div class="outbound-info">
            <strong data-testid="outbound-messaging-state">
              {outboundMessaging.paused
                ? 'Outbound patient messaging paused'
                : 'Outbound patient messaging active'}
            </strong>
            <span class="muted" data-testid="outbound-messaging-detail">
              {outboundMessaging.pending_count} pending · {outboundMessaging.dedup_window_minutes} min duplicate guard{#if outboundMessaging.paused && outboundMessaging.reason} · {outboundMessaging.reason}{/if}
            </span>
          </div>
          {#if ontoggleoutboundpause}
            <button
              type="button"
              class="action"
              class:primary={outboundMessaging.paused}
              data-testid="outbound-messaging-toggle"
              onclick={() => ontoggleoutboundpause(!outboundMessaging.paused)}
            >
              {outboundMessaging.paused ? 'Resume messaging' : 'Pause messaging'}
            </button>
          {/if}
        </section>
      {/if}
      {#if integrations.length === 0}
        <p class="muted" data-testid="integrations-empty">No integrations are configured.</p>
      {:else}
        <table data-testid="integrations-table">
          <thead>
            <tr>
              <th>Integration</th>
              <th>Kind</th>
              <th>Status</th>
              <th>Last successful sync</th>
              <th>Alert role</th>
              <th>Unsynced</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {#each integrations as item (item.id)}
              {@const highlighted = selected?.id === item.id}
              <tr
                data-testid="integration-row"
                data-integration-id={item.id}
                data-integration-name={item.name}
                data-status={item.status}
                data-highlighted={highlighted ? 'true' : 'false'}
                class:highlighted
                onclick={() => onhighlight(item.id)}
              >
                <td data-field="name">{item.name}</td>
                <td data-field="kind">{integrationKindLabel(item.kind)}</td>
                <td data-field="status">{labelFor(item.status)}</td>
                <td data-field="last-success" class:mono={item.last_success_at !== null}>{item.last_success_at ?? 'Never'}</td>
                <td data-field="alert-role">{item.alert_role_name}</td>
                <td data-field="unsynced" class="tnum">{item.unsynced_records.length}</td>
                <td class="actions">
                  {#if item.allowed_actions.includes('rerun')}
                    <button
                      type="button"
                      class="action primary"
                      data-testid="integration-rerun"
                      onclick={() => onrerun(item)}
                    >
                      Re-run
                    </button>
                  {/if}
                  {#if item.allowed_actions.includes('pause')}
                    <button
                      type="button"
                      class="action"
                      data-testid="integration-pause"
                      onclick={() => ontogglepause(item)}
                    >
                      Pause
                    </button>
                  {:else if item.allowed_actions.includes('resume')}
                    <button
                      type="button"
                      class="action"
                      data-testid="integration-resume"
                      onclick={() => ontogglepause(item)}
                    >
                      Resume
                    </button>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      {#if selected !== null}
        {#if selected.last_error !== null}
          <div class="error-summary" data-testid="integration-last-error">
            <strong>Last error:</strong> {selected.last_error}
          </div>
        {/if}

        <h3>Active failure notifications · {selected.name}</h3>
        {#if selected.active_alerts.length === 0}
          <p class="muted" data-testid="integration-alerts-empty">No unread failure notifications.</p>
        {:else}
          <table data-testid="integration-alerts">
            <thead>
              <tr>
                <th>Notified role</th>
                <th>Recipient</th>
                <th>Message</th>
                <th>Raised at (UTC)</th>
              </tr>
            </thead>
            <tbody>
              {#each selected.active_alerts as alert (alert.id)}
                <tr data-testid="integration-alert-row">
                  <td data-field="role">{alert.role_name}</td>
                  <td data-field="user">{alert.user_name}</td>
                  <td data-field="message">{alert.message}</td>
                  <td class="mono">{alert.created_at}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}

        <h3>Unsynced records · {selected.name}</h3>
        {#if selected.unsynced_records.length === 0}
          <p class="muted" data-testid="integration-unsynced-empty">All records are synced.</p>
        {:else}
          <table data-testid="integration-unsynced">
            <thead>
              <tr>
                <th>Record type</th>
                <th>Record ID</th>
                <th>Status</th>
                <th>Attempts</th>
                <th>Error</th>
              </tr>
            </thead>
            <tbody>
              {#each selected.unsynced_records as record (record.id)}
                <tr data-testid="integration-unsynced-row" data-record-id={record.id} data-status={record.status}>
                  <td data-field="entity-type">{auditTableLabel(record.entity_type)}</td>
                  <td data-field="entity-id" class="mono">{record.entity_id}</td>
                  <td data-field="status">{labelFor(record.status)}</td>
                  <td data-field="attempts" class="tnum">{record.attempts}</td>
                  <td data-field="error">{record.error_message ?? '—'}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {/if}
    </div>

    <div class="foot">
      <div class="hints">
        <span><kbd>j</kbd>/<kbd>k</kbd> Select</span>
        <span><kbd>r</kbd> Re-run unsynced</span>
        <span><kbd>p</kbd> Pause / Resume</span>
        <span><kbd>Esc</kbd> Close</span>
      </div>
    </div>
</OverlayCard>

<style>
  .body-scroll {
    overflow-y: auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  h3 {
    margin: 4px 0 0;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
  }

  .muted {
    margin: 4px 0 0;
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .error-summary {
    padding: 8px 12px;
    border: 1px solid var(--alert);
    background: var(--surface);
    border-radius: 6px;
    font-size: var(--text-sm);
  }

  th,
  td {
    vertical-align: top;
  }

  th {
    font-size: var(--text-sm);
  }

  .actions {
    display: flex;
    gap: 6px;
  }

  .action {
    border: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
    border-radius: 6px;
    padding: 3px 10px;
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .action.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .outbound-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    margin-bottom: var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--bg);
    font-size: var(--text-sm);
  }

  .outbound-banner.paused {
    border-color: var(--warn-ink);
    background: var(--warn-bg);
  }

  .outbound-info {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-top: 8px;
    border-top: 1px solid var(--hairline);
  }

  .hints {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  kbd {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    padding: 1px 4px;
    border: 1px solid var(--hairline);
    border-radius: 3px;
    color: var(--ink);
  }
</style>
