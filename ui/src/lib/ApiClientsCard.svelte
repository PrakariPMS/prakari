<script lang="ts">
  import type {
    ApiClientPayload,
    CreatedApiClientPayload,
    TlsStatusPayload,
  } from './api/types';
  import {
    buildMcpSnippet,
    copyText,
    resolveMcpEndpoint,
    scopesIncludePhi,
    type ClaudeDesktopTransport,
    type McpClientId,
  } from './mcpConfig';

  type Props = {
    clients: readonly ApiClientPayload[];
    tls: TlsStatusPayload | null;
    highlightedId: string | null;
    created: CreatedApiClientPayload | null;
    onclose: () => void;
    onhighlight: (id: string) => void;
    oncreate: () => void;
    oncreateai: () => void;
    onrevoke: (client: ApiClientPayload) => void;
  };

  let {
    clients,
    tls,
    highlightedId,
    created,
    onclose,
    onhighlight,
    oncreate,
    oncreateai,
    onrevoke,
  }: Props = $props();

  const CLIENT_TABS: readonly { id: McpClientId; label: string }[] = [
    { id: 'claude-code', label: 'Claude Code' },
    { id: 'cursor', label: 'Cursor' },
    { id: 'claude-desktop', label: 'Claude Desktop' },
    { id: 'http', label: 'HTTP / Other' },
  ];

  let activeClient = $state<McpClientId>('claude-code');
  let desktopTransport = $state<ClaudeDesktopTransport>('remote');
  let copiedTarget = $state<'token' | 'snippet' | null>(null);
  let copyFailedTarget = $state<'token' | 'snippet' | null>(null);

  const selectedClient = $derived(
    clients.find((client) => client.id === highlightedId) ?? clients[0] ?? null,
  );

  const origin = $derived(typeof window !== 'undefined' ? window.location.origin : '');
  const mcpInfo = $derived(resolveMcpEndpoint(origin, tls));
  const createdHasPhi = $derived(created !== null && scopesIncludePhi(created.scopes));
  const activeSnippet = $derived(
    created !== null && created.token !== null
      ? buildMcpSnippet(activeClient, mcpInfo.url, created.token, desktopTransport)
      : null,
  );

  async function handleCopy(target: 'token' | 'snippet', text: string): Promise<void> {
    const result = await copyText(text);
    if (result === 'copied') {
      copiedTarget = target;
      copyFailedTarget = null;
    } else {
      copiedTarget = null;
      copyFailedTarget = target;
    }
  }
</script>

<div class="layer" data-testid="api-clients-card" role="dialog" aria-label="API clients">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>API clients & AI assistants</h2>
        <p class="muted" data-testid="api-clients-reference">
          Versioned API v1.0.0 · OpenAPI at <span class="mono">/api/v1/openapi.json</span> · MCP endpoint at <span class="mono" data-testid="api-clients-mcp-url">{mcpInfo.url}</span>
        </p>
      </div>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>

    <div class="body-scroll">
      {#if created !== null && created.token !== null}
        <div class="token-box" data-testid="api-client-created-token">
          <div class="token-head">
            <div class="token-title">
              Issued {created.sandbox ? 'read-only (writes blocked)' : 'production'} token for {created.name} (shown once)
            </div>
            <button
              type="button"
              class="action"
              data-testid="mcp-copy-token"
              onclick={() => void handleCopy('token', created.token ?? '')}
            >
              {copiedTarget === 'token' ? 'Copied token' : copyFailedTarget === 'token' ? 'Select & copy' : 'Copy token'}
            </button>
          </div>

          <code class="mono token-value" data-testid="api-client-token-value">{created.token}</code>

          {#if createdHasPhi}
            <div class="notice warn" data-testid="mcp-phi-warning" role="status">
              HIPAA-sanitized by default: patient names return as initials (e.g. "J. S.") with masked identifiers unless the doctor explicitly overrides disclosure for the current session (auto-expires after 30 min). Use an AI provider with a signed HIPAA BAA or a local on-LAN model (Ollama / LM Studio) before overriding to reveal full PHI.
            </div>
          {:else}
            <div class="notice neutral" data-testid="mcp-no-phi-badge" role="status">
              No PHI — aggregate practice analytics only. No patient names, dates of birth, or clinical notes are exposed.
            </div>
          {/if}

          {#if mcpInfo.plainHttpWarning}
            <div class="notice warn" data-testid="mcp-tls-warning" role="status">
              LAN HTTPS is inactive — AI traffic to this URL is unencrypted on your office network. Enable LAN TLS for encrypted connections.
            </div>
          {/if}

          {#if mcpInfo.isLanOrLocal}
            <p class="muted" data-testid="mcp-lan-note">
              Office LAN address: connect from desktop AI apps on this network (Claude Desktop, Claude Code, Cursor, VS Code, local models). Cloud web connectors (chatgpt.com, claude.ai web) cannot reach private LAN addresses.
            </p>
          {/if}

          {#if activeSnippet !== null}
            <div class="connect-block" data-testid="mcp-connect-panel">
              <div class="tabs" role="tablist" aria-label="AI client configuration" data-testid="mcp-client-tabs">
                {#each CLIENT_TABS as tab (tab.id)}
                  <button
                    type="button"
                    role="tab"
                    class="tab"
                    class:on={activeClient === tab.id}
                    aria-selected={activeClient === tab.id}
                    data-testid={`mcp-tab-${tab.id}`}
                    onclick={() => {
                      activeClient = tab.id;
                      copiedTarget = null;
                      copyFailedTarget = null;
                    }}
                  >
                    {tab.label}
                  </button>
                {/each}
              </div>

              {#if activeClient === 'claude-desktop'}
                <div class="transport-row" data-testid="mcp-desktop-transport">
                  <button
                    type="button"
                    class="subtab"
                    class:on={desktopTransport === 'remote'}
                    data-testid="mcp-desktop-remote"
                    onclick={() => (desktopTransport = 'remote')}
                  >
                    Zero-install (npx mcp-remote)
                  </button>
                  <button
                    type="button"
                    class="subtab"
                    class:on={desktopTransport === 'stdio'}
                    data-testid="mcp-desktop-stdio"
                    onclick={() => (desktopTransport = 'stdio')}
                  >
                    Local binary (prakari-admin mcp-stdio)
                  </button>
                </div>
              {/if}

              <div class="snippet-head">
                <span class="muted" data-testid="mcp-config-hint">{activeSnippet.fileHint}</span>
                <button
                  type="button"
                  class="action"
                  data-testid="mcp-copy-snippet"
                  onclick={() => void handleCopy('snippet', activeSnippet.snippet)}
                >
                  {copiedTarget === 'snippet' ? 'Copied config' : copyFailedTarget === 'snippet' ? 'Select & copy' : 'Copy config'}
                </button>
              </div>
              <pre class="mono snippet-code" data-testid="mcp-config-snippet">{activeSnippet.snippet}</pre>
            </div>
          {/if}
        </div>
      {/if}

      <h3>Scoped clients</h3>
      {#if clients.length === 0}
        <p class="muted" data-testid="api-clients-empty">No API clients configured.</p>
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
                <td data-field="limit" class="tnum">{client.rate_limit_per_minute}/min</td>
                <td data-field="requests" class="tnum">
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
        <span><kbd>a</kbd> AI assistant</span>
        <span><kbd>n</kbd> New client</span>
        <span><kbd>x</kbd> Revoke</span>
        <span><kbd>Esc</kbd> Close</span>
      </div>
      <div class="foot-actions">
        <button type="button" class="action" data-testid="api-client-new" onclick={oncreate}>
          New API client <kbd>n</kbd>
        </button>
        <button type="button" class="action primary" data-testid="api-client-new-ai" onclick={oncreateai}>
          Connect AI assistant <kbd>a</kbd>
        </button>
      </div>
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
    gap: var(--space-3);
    padding: var(--space-4);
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
    gap: var(--space-3);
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
    gap: var(--space-3);
  }

  h3 {
    margin: var(--space-1) 0 0;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
  }

  .muted {
    margin: var(--space-1) 0 0;
    color: var(--secondary);
    font-size: var(--text-sm);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .token-box {
    padding: var(--space-3);
    border: 1px solid var(--accent-line);
    background: var(--surface);
    border-radius: var(--radius-card);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .token-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .token-title {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--ink);
  }

  .token-value {
    padding: var(--space-2);
    background: var(--ground);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    word-break: break-all;
    user-select: all;
  }

  .notice {
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-card);
    font-size: var(--text-sm);
    line-height: 1.4;
  }

  .notice.warn {
    background: var(--warn-fill);
    color: var(--warn-ink);
    border: 1px solid var(--chip-warn-border);
  }

  .notice.neutral {
    background: var(--chip-bg);
    color: var(--secondary);
    border: 1px solid var(--chip-border);
  }

  .connect-block {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding-top: var(--space-1);
    border-top: 1px solid var(--hairline);
  }

  .tabs,
  .transport-row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .tab,
  .subtab {
    border: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
    border-radius: var(--radius-card);
    padding: var(--space-1) var(--space-3);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }

  .tab:hover,
  .subtab:hover {
    background: var(--hover);
  }

  .tab.on,
  .subtab.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent-ink);
  }

  .snippet-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .snippet-code {
    margin: 0;
    padding: var(--space-3);
    background: var(--ground);
    color: var(--ink);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    overflow-x: auto;
    white-space: pre;
    user-select: all;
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
    border-radius: var(--radius-card);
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
    border-radius: var(--radius-card);
    padding: var(--space-1) var(--space-3);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }

  .action:hover {
    background: var(--hover);
  }

  .action.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--on-accent);
  }

  .action.primary:hover {
    background: var(--accent-ink);
    border-color: var(--accent-ink);
  }

  .action.primary kbd {
    background: var(--surface);
    color: var(--ink);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
  }

  .foot-actions {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .hints {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
    font-size: var(--text-sm);
    color: var(--secondary);
  }

  kbd {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    padding: 1px 4px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
  }
</style>
