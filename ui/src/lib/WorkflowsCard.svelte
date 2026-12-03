<script lang="ts">
  import type {
    GlobalAutomationStatusPayload,
    RulePackImportPreviewPayload,
    RulePackImportResultPayload,
    WorkflowApprovalPayload,
    WorkflowRulePayload,
    WorkflowRuleVersionPayload,
    WorkflowRunPayload,
  } from './api/types';
  import {
    WORKFLOW_RULE_STATUS_LABELS,
    type RulePackJson,
    type WorkflowPreviewPayload,
    type WorkflowRuleSpec,
  } from './menu/workflows';
  import WorkflowRuleEditor from './WorkflowRuleEditor.svelte';
  import WorkflowRunsDrawer from './WorkflowRunsDrawer.svelte';

  type Props = {
    officeId: string | null;
    globalStatus: GlobalAutomationStatusPayload;
    rules: readonly WorkflowRulePayload[];
    runs: readonly WorkflowRunPayload[];
    approvals: readonly WorkflowApprovalPayload[];
    busy: boolean;
    preview: WorkflowPreviewPayload | null;
    previewError: string | null;
    versionsByRule: Readonly<Record<string, readonly WorkflowRuleVersionPayload[]>>;
    exportedPack: RulePackJson | null;
    importPreview: RulePackImportPreviewPayload | null;
    importResult: RulePackImportResultPayload | null;
    onclose: () => void;
    ontoggleglobalpause: (paused: boolean) => void;
    onpreview: (spec: WorkflowRuleSpec) => void;
    oncreatedraft: (draft: {
      slug: string;
      name: string;
      description: string | null;
      office_id: string | null;
      debounce_seconds: number;
      max_recursion_depth: number;
      spec: WorkflowRuleSpec;
    }) => void;
    onactivate: (rule: WorkflowRulePayload) => void;
    onpause: (rule: WorkflowRulePayload) => void;
    onresume: (rule: WorkflowRulePayload) => void;
    onloadversions: (ruleId: string) => void;
    onrollback: (ruleId: string, versionNumber: number) => void;
    onresolveapproval: (approval: WorkflowApprovalPayload, approve: boolean) => void;
    onexportpack: (packName: string) => void;
    onpreviewpack: (pack: RulePackJson) => void;
    onimportpack: (pack: RulePackJson) => void;
    onrefresh: () => void;
  };

  let {
    officeId,
    globalStatus,
    rules,
    runs,
    approvals,
    busy,
    preview,
    previewError,
    versionsByRule,
    exportedPack,
    importPreview,
    importResult,
    onclose,
    ontoggleglobalpause,
    onpreview,
    oncreatedraft,
    onactivate,
    onpause,
    onresume,
    onloadversions,
    onrollback,
    onresolveapproval,
    onexportpack,
    onpreviewpack,
    onimportpack,
    onrefresh,
  }: Props = $props();

  let tab = $state<'rules' | 'runs' | 'approvals' | 'packs'>('rules');
  let showEditor = $state(false);
  let expandedRuleId = $state<string | null>(null);
  let packName = $state('Practice Automation Pack');
  let importJsonText = $state('');
  let packParseError = $state<string | null>(null);

  function parseImportJson(): RulePackJson | null {
    packParseError = null;
    try {
      const parsed = JSON.parse(importJsonText);
      return parsed as RulePackJson;
    } catch {
      packParseError = 'Invalid JSON rule pack.';
      return null;
    }
  }

  function handleToggleVersions(ruleId: string): void {
    if (expandedRuleId === ruleId) {
      expandedRuleId = null;
    } else {
      expandedRuleId = ruleId;
      onloadversions(ruleId);
    }
  }
</script>

<div class="layer" data-testid="workflows-card" role="dialog" aria-label="Workflow automation">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2>Workflow Automation</h2>
        <p class="muted" data-testid="workflows-summary">
          {rules.length} rule(s) · {runs.length} recent run(s) · {approvals.length} approval(s)
          {#if globalStatus.global_paused}
            · <strong>GLOBAL PAUSE ACTIVE</strong>
          {/if}
        </p>
      </div>
      <div class="head-controls">
        <button
          type="button"
          class="btn"
          data-testid="workflows-global-pause-btn"
          disabled={busy}
          onclick={() => ontoggleglobalpause(!globalStatus.global_paused)}
        >
          {globalStatus.global_paused ? 'Resume all automations' : 'Pause all automations'}
        </button>
        <button type="button" class="btn" disabled={busy} onclick={onrefresh}>Refresh</button>
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>

    <div class="tabs" role="tablist">
      <button
        type="button"
        class:active={tab === 'rules'}
        data-testid="workflows-tab-rules"
        onclick={() => (tab = 'rules')}
      >
        Rules & Recipes ({rules.length})
      </button>
      <button
        type="button"
        class:active={tab === 'runs'}
        data-testid="workflows-tab-runs"
        onclick={() => (tab = 'runs')}
      >
        Run History & Trace ({runs.length})
      </button>
      <button
        type="button"
        class:active={tab === 'approvals'}
        data-testid="workflows-tab-approvals"
        onclick={() => (tab = 'approvals')}
      >
        Approvals ({approvals.length})
      </button>
      <button
        type="button"
        class:active={tab === 'packs'}
        data-testid="workflows-tab-packs"
        onclick={() => (tab = 'packs')}
      >
        Rule Packs (JSON)
      </button>
    </div>

    <div class="body-scroll">
      {#if tab === 'rules'}
        <div class="toolbar">
          <button
            type="button"
            class="btn primary"
            data-testid="workflows-new-rule-btn"
            onclick={() => (showEditor = !showEditor)}
          >
            {showEditor ? 'Hide Rule Editor' : '+ New Rule / Recipe'}
          </button>
        </div>

        {#if showEditor}
          <WorkflowRuleEditor
            {officeId}
            {busy}
            {preview}
            {previewError}
            {onpreview}
            onsave={(draft) => {
              oncreatedraft(draft);
              showEditor = false;
            }}
            oncancel={() => (showEditor = false)}
          />
        {/if}

        {#if rules.length === 0}
          <p class="muted" data-testid="workflows-empty">
            No workflow rules configured yet. Use "+ New Rule / Recipe" to configure one and preview it safely before activating.
          </p>
        {:else}
          <table data-testid="workflows-rules-table">
            <thead>
              <tr>
                <th>Rule</th>
                <th>Status</th>
                <th>Version</th>
                <th>Actions</th>
              </tr>
            </thead>
            <tbody>
              {#each rules as rule (rule.id)}
                <tr data-testid="workflow-rule-row" data-rule-slug={rule.slug} data-status={rule.status}>
                  <td>
                    <strong>{rule.name}</strong>
                    <div class="muted mono">{rule.slug}</div>
                  </td>
                  <td>{WORKFLOW_RULE_STATUS_LABELS[rule.status] ?? rule.status}</td>
                  <td class="mono">
                    v{rule.active_version_number ?? rule.current_version_number}
                    (latest v{rule.current_version_number})
                  </td>
                  <td class="actions">
                    {#if rule.allowed_actions.includes('activate') || rule.allowed_actions.includes('approve')}
                      <button
                        type="button"
                        class="btn primary"
                        data-testid="workflow-activate-btn"
                        disabled={busy}
                        onclick={() => onactivate(rule)}
                      >
                        Activate
                      </button>
                    {/if}
                    {#if rule.allowed_actions.includes('pause')}
                      <button
                        type="button"
                        class="btn"
                        data-testid="workflow-pause-btn"
                        disabled={busy}
                        onclick={() => onpause(rule)}
                      >
                        Pause
                      </button>
                    {/if}
                    {#if rule.allowed_actions.includes('resume')}
                      <button
                        type="button"
                        class="btn"
                        data-testid="workflow-resume-btn"
                        disabled={busy}
                        onclick={() => onresume(rule)}
                      >
                        Resume
                      </button>
                    {/if}
                    <button
                      type="button"
                      class="btn"
                      data-testid="workflow-versions-btn"
                      onclick={() => handleToggleVersions(rule.id)}
                    >
                      Versions
                    </button>
                  </td>
                </tr>
                {#if expandedRuleId === rule.id}
                  <tr class="versions-row">
                    <td colspan="4">
                      {#each versionsByRule[rule.id] ?? [] as ver (ver.id)}
                        <div class="ver-item">
                          <span class="mono">v{ver.version_number}</span> · {ver.trigger_kind} · {ver.created_at}
                          {#if rule.allowed_actions.includes('rollback') && rule.active_version_number !== ver.version_number}
                            <button
                              type="button"
                              class="btn"
                              data-testid="workflow-rollback-btn"
                              disabled={busy}
                              onclick={() => onrollback(rule.id, ver.version_number)}
                            >
                              Rollback to v{ver.version_number}
                            </button>
                          {/if}
                        </div>
                      {/each}
                    </td>
                  </tr>
                {/if}
              {/each}
            </tbody>
          </table>
        {/if}
      {:else if tab === 'runs'}
        <WorkflowRunsDrawer {runs} />
      {:else if tab === 'approvals'}
        {#if approvals.length === 0}
          <p class="muted" data-testid="workflows-approvals-empty">No workflow proposals pending review.</p>
        {:else}
          <table>
            <thead>
              <tr>
                <th>Rule</th>
                <th>Action</th>
                <th>Summary</th>
                <th>Status</th>
                <th>Decision</th>
              </tr>
            </thead>
            <tbody>
              {#each approvals as appr (appr.id)}
                <tr data-testid="workflow-approval-row">
                  <td>{appr.rule_name}</td>
                  <td class="mono">{appr.proposed_action}</td>
                  <td>{appr.summary}</td>
                  <td>{appr.status}</td>
                  <td class="actions">
                    {#if appr.allowed_actions.includes('approve')}
                      <button
                        type="button"
                        class="btn primary"
                        data-testid="workflow-approve-btn"
                        disabled={busy}
                        onclick={() => onresolveapproval(appr, true)}
                      >
                        Approve
                      </button>
                    {/if}
                    {#if appr.allowed_actions.includes('reject')}
                      <button
                        type="button"
                        class="btn"
                        data-testid="workflow-reject-btn"
                        disabled={busy}
                        onclick={() => onresolveapproval(appr, false)}
                      >
                        Reject
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {:else}
        <div class="packs-pane" data-testid="workflows-packs-pane">
          <section>
            <h4>Export Rule Pack (JSON)</h4>
            <div class="row-controls">
              <input type="text" bind:value={packName} placeholder="Pack name" />
              <button
                type="button"
                class="btn"
                data-testid="workflow-export-pack-btn"
                disabled={busy}
                onclick={() => onexportpack(packName)}
              >
                Export JSON Pack
              </button>
            </div>
            {#if exportedPack}
              <pre class="pack-json mono" data-testid="workflow-exported-pack-json">{JSON.stringify(exportedPack, null, 2)}</pre>
            {/if}
          </section>

          <section>
            <h4>Import Rule Pack (Draft-First)</h4>
            <textarea
              rows="6"
              bind:value={importJsonText}
              data-testid="workflow-import-pack-input"
              placeholder="Paste prakari.rule_pack/v1 JSON here..."
            ></textarea>
            <div class="row-controls">
              <button
                type="button"
                class="btn"
                data-testid="workflow-preview-pack-btn"
                disabled={busy}
                onclick={() => {
                  const parsed = parseImportJson();
                  if (parsed) onpreviewpack(parsed);
                }}
              >
                Validate & Preview Import
              </button>
              <button
                type="button"
                class="btn primary"
                data-testid="workflow-import-pack-btn"
                disabled={busy}
                onclick={() => {
                  const parsed = parseImportJson();
                  if (parsed) onimportpack(parsed);
                }}
              >
                Import as Drafts
              </button>
            </div>
            {#if packParseError}
              <p class="err">{packParseError}</p>
            {/if}
            {#if importPreview}
              <div class="preview-box" data-testid="workflow-pack-preview">
                Schema valid: {importPreview.schema_valid ? 'Yes' : 'No'} · Valid rules: {importPreview.valid_rule_count}
                · Conflicts: {importPreview.conflicts.length} · Missing dependencies: {importPreview.missing_dependencies.length}
              </div>
            {/if}
            {#if importResult}
              <div class="preview-box" data-testid="workflow-pack-imported">
                Imported {importResult.imported_rule_ids.length} rule(s) in Draft state.
              </div>
            {/if}
          </section>
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
  }
  .panel {
    position: relative;
    width: min(1040px, 94vw);
    max-height: 88vh;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    color: var(--ink);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    overflow: hidden;
    font-size: var(--text-base);
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 14px 18px;
    border-bottom: 1px solid var(--hairline);
  }
  .head h2 {
    margin: 0;
    font-size: var(--text-lg);
  }
  .head-controls {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .close {
    border: 0;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    cursor: pointer;
    padding: 2px 6px;
  }
  .tabs {
    display: flex;
    gap: 4px;
    padding: 8px 18px 0;
    border-bottom: 1px solid var(--hairline);
  }
  .tabs button {
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--ink);
    padding: 8px 12px;
    cursor: pointer;
    font-size: var(--text-base);
  }
  .tabs button.active {
    border-bottom-color: var(--accent);
    font-weight: 600;
  }
  .body-scroll {
    padding: 16px 18px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .toolbar,
  .row-controls,
  .actions {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-base);
  }
  th,
  td {
    padding: 8px;
    border-bottom: 1px solid var(--hairline);
    text-align: left;
    vertical-align: top;
  }
  .btn {
    padding: 5px 10px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--surface);
    color: var(--ink);
    cursor: pointer;
    font-size: var(--text-sm);
  }
  .btn.primary {
    background: var(--accent);
    color: var(--on-accent);
    border-color: var(--accent);
  }
  .ver-item {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 4px 0;
  }
  .packs-pane {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  textarea {
    width: 100%;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    padding: 8px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--surface);
    color: var(--ink);
  }
  .pack-json {
    max-height: 220px;
    overflow: auto;
    padding: 8px;
    border: 1px solid var(--hairline);
    background: var(--ground);
    border-radius: 4px;
  }
  .preview-box {
    padding: 8px 10px;
    border: 1px solid var(--accent);
    border-radius: 4px;
    font-size: var(--text-base);
  }
  .muted {
    color: var(--secondary);
    margin: 2px 0 0;
    font-size: var(--text-sm);
  }
  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .err {
    color: var(--alert);
    font-size: var(--text-base);
  }
</style>
