<script lang="ts">
  import type { ApiClientPayload, CreatedApiClientPayload } from './api/types';

  type Props = {
    clients: readonly ApiClientPayload[];
    highlightedId: string | null;
    created: CreatedApiClientPayload | null;
    onclose: () => void;
    onhighlight: (id: string) => void;
    oncreate: () => void;
    onrevoke: (client: ApiClientPayload) => void;
  };

  let { clients, highlightedId, created, onclose, onhighlight, oncreate, onrevoke }: Props = $props();

  const selectedClient = $derived(
    clients.find((client) => client.id === highlightedId) ?? clients[0] ?? null,
  );
</script>

<div class="layer" data-testid="api-clients-card" role="dialog" aria-label="API clients">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>API clients</h2>
        <p class="muted" data-testid="api-clients-reference">
          Versioned API v1.0.0 · OpenAPI reference at <span class="mono">/api/v1/openapi.json</span> · Sandbox &amp; per-client rate limits
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>

    {#if created !== null && created.token !== null}
      <div class="token-box" data-testid="api-client-created-token">
        <div class="token-title">
          Issued {created.sandbox ? 'sandbox' : 'production'} token for {created.name} (shown once)
        </div>
        <code class="mono token-value" data-testid="api-client-token-value">{created.token}</code>
      </div>
    {/if}

    <div class="body-scroll">
      <h3>Scoped clients</h3>
      {#if clients.length === 0}
        <p class="muted" data-testid="api-clients-empty">No API clients configured yet. Press n to create one.</p>
      {:else}
        <table data-testid="api-clients-table">
          <thead>
            <tr>
              <th>Client</th>
              <th>Prefix</th>
              <th>Env</th>
              <th>Scopes</th>
              <th>Limit</th>
              <th>Requests</th>
              <th>Status</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {#each clients as client (client.id)}
              {@const highlighted = selectedClient?.id === client.id}
              <tr
                data-testid="api-client-row"
                data-client-id={client.id}
                data-highlighted={highlighted ? 'true' : 'false'}
                class:highlighted
                onclick={() => onhighlight(client.id)}
              >
                <td data-field="name">{client.name}</td>
                <td data-field="prefix" class="mono">{client.key_prefix}</td>
                <td data-field="env">{client.sandbox ? 'Sandbox' : 'Production'}</td>
                <td data-field="scopes" class="mono">{client.scopes.join(', ')}</td>
                <td data-field="limit" class="mono">{client.rate_limit_per_minute}/min</td>
                <td data-field="requests" class="mono">
                  {client.total_requests} ({client.rate_limited_requests} limited)
                </td>
                <td data-field="status">{client.revoked_at === null ? 'Active' : 'Revoked'}</td>
                <td>
                  {#if client.revoked_at === null}
                    <button
                      type="button"
                      class="action"
                      data-testid="api-client-revoke"
                      onclick={() => onrevoke(client)}
                    >
                      Revoke
                    </button>
                  {:else}
                    <span class="muted">—</span>
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}

      {#if selectedClient !== null}
        <h3>Recent API requests · {selectedClient.name}</h3>
        {#if selectedClient.recent_logs.length === 0}
          <p class="muted" data-testid="api-client-logs-empty">No API requests logged for this client yet.</p>
        {:else}
          <table data-testid="api-client-logs">
            <thead>
              <tr>
                <th>Time (UTC)</th>
                <th>Method</th>
                <th>Path</th>
                <th>Status</th>
                <th>Rate limit</th>
              </tr>
            </thead>
            <tbody>
              {#each selectedClient.recent_logs as log (log.id)}
                <tr data-testid="api-client-log-row" data-status={log.status} data-rate-limited={log.rate_limited ? 'true' : 'false'}>
                  <td class="mono">{log.occurred_at}</td>
                  <td class="mono">{log.method}</td>
                  <td class="mono">{log.path}</td>
                  <td class="mono">{log.status}</td>
                  <td>{log.rate_limited ? 'Rate limited (429)' : 'Allowed'}</td>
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
        <span><kbd>n</kbd> New API client</span>
        <span><kbd>x</kbd> Revoke</span>
        <span><kbd>Esc</kbd> Close</span>
      </div>
      <button type="button" class="action primary" data-testid="api-client-new" onclick={oncreate}>
        New API client
      </button>
    </div>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 8vh 16px 64px;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(1040px, 100%);
    max-height: calc(100vh - 8vh - 80px);
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
    background: var(--surface);
    color: var(--ink);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .head h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  .body-scroll {
    overflow-y: auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  h3 {
    margin: 4px 0 0;
    font-size: var(--text-sm);
    font-weight: 650;
    color: var(--secondary);
    text-transform: uppercase;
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

  .token-box {
    padding: 10px 12px;
    border: 1px solid var(--accent);
    background: var(--surface);
    border-radius: 6px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .token-title {
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .token-value {
    word-break: break-all;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    text-align: left;
    padding: 6px 8px;
    border-bottom: 1px solid var(--hairline);
    vertical-align: top;
  }

  th {
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  tr.highlighted td {
    background: var(--hairline);
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    line-height: 1;
    cursor: pointer;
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
