<script lang="ts">
  import {
    auditTableLabel,
    claimStatusLabel,
    documentKindLabel,
    permissionLabel,
    regionTargetLabel,
    sentenceWords,
  } from './labels';
  import type {
    BundleClaimPayload,
    BundleConsentPayload,
    BundleProcedurePayload,
    RecordBundlePayload,
  } from './api/types';

  type Props = {
    bundle: RecordBundlePayload;
    highlightedProcedureId: string | null;
    onclose: () => void;
    onhighlight: (procedureId: string) => void;
    onfocusprocedure: (procedureId: string | null) => void;
    onprint: () => void;
  };

  let {
    bundle,
    highlightedProcedureId,
    onclose,
    onhighlight,
    onfocusprocedure,
    onprint,
  }: Props = $props();

  const focusedProcedure = $derived(
    bundle.procedure_id === null
      ? null
      : (bundle.procedures.find((item) => item.id === bundle.procedure_id) ?? null),
  );

  function dollars(cents: number | null): string {
    if (cents === null) return '—';
    return `$${(cents / 100).toFixed(2)}`;
  }

  function procedureTarget(proc: BundleProcedurePayload): string {
    if (proc.tooth !== null) {
      return proc.surfaces !== null ? `#${proc.tooth} ${proc.surfaces}` : `#${proc.tooth}`;
    }
    return regionTargetLabel(proc.region_kind, proc.region);
  }

  function formTypeLabel(kind: string): string {
    if (kind === 'treatment_consent') return 'Treatment consent';
    if (kind === 'hipaa_acknowledgment') return 'HIPAA acknowledgment';
    if (kind === 'financial_policy') return 'Financial policy';
    return kind;
  }

  function consentDetail(consent: BundleConsentPayload): string {
    if (consent.refusal_reason === null) {
      return `Signed by ${consent.signer_name ?? '—'} on ${consent.signed_on}`;
    }
    const note = consent.refusal_note === null ? '' : ` (${consent.refusal_note})`;
    return `Declined: ${consent.refusal_reason}${note} on ${consent.signed_on}`;
  }

  function claimPaidCents(claim: BundleClaimPayload): number {
    return claim.lines.reduce((sum, line) => sum + line.paid_cents, 0);
  }
</script>

<div class="layer" data-testid="record-bundle-card" data-print-host role="dialog" aria-label="Care-dispute record bundle">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <div>
        <h2 data-testid="bundle-title">
          Record bundle · {bundle.patient_name}{bundle.chart_number ? ` (${bundle.chart_number})` : ''}
        </h2>
        <p class="muted" data-testid="bundle-meta">
          Scope: {focusedProcedure === null ? 'All records' : `${focusedProcedure.code} ${procedureTarget(focusedProcedure)} (${focusedProcedure.service_date})`}
          · Chart state as of {bundle.as_of}
          · Pulled by {bundle.pulled_by_name}
          · Reason: {bundle.reason}
        </p>
      </div>
      <div class="head-actions">
        {#if bundle.procedure_id !== null}
          <button type="button" class="action" data-testid="bundle-show-all" onclick={() => onfocusprocedure(null)}>
            All records <kbd>a</kbd>
          </button>
        {/if}
        <button type="button" class="action" data-testid="bundle-print" onclick={onprint}>
          Print <kbd>p</kbd>
        </button>
        <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
      </div>
    </div>

    <section data-testid="bundle-procedures">
      <h3>Completed procedures ({bundle.procedures.length})</h3>
      {#if bundle.procedures.length === 0}
        <p class="muted" data-testid="bundle-procedures-empty">No completed procedures on file.</p>
      {:else}
        <table>
          <thead>
            <tr>
              <th>Date</th>
              <th>Code</th>
              <th>Target</th>
              <th>Provider</th>
              <th>Fee</th>
              <th>Scope</th>
            </tr>
          </thead>
          <tbody>
            {#each bundle.procedures as proc (proc.id)}
              {@const highlighted = highlightedProcedureId === proc.id}
              <tr
                data-testid="bundle-procedure-row"
                data-procedure-id={proc.id}
                data-selected={proc.selected ? 'true' : 'false'}
                data-highlighted={highlighted ? 'true' : 'false'}
                class:highlighted
                onclick={() => {
                  onhighlight(proc.id);
                  onfocusprocedure(proc.id);
                }}
              >
                <td class="mono" data-field="date">{proc.service_date}</td>
                <td data-field="code">{proc.code} · {proc.description}</td>
                <td data-field="target">{procedureTarget(proc)}</td>
                <td data-field="provider">{proc.provider_name}</td>
                <td class="tnum" data-field="fee">{dollars(proc.fee_cents)}</td>
                <td data-field="scope">{proc.selected ? 'Focused' : '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>

    <section data-testid="bundle-chart-state">
      <h3>Chart state as of {bundle.chart_state.as_of}</h3>
      {#if bundle.chart_state.teeth.length === 0 && bundle.chart_state.regions.length === 0}
        <p class="muted" data-testid="bundle-chart-state-empty">No recorded tooth findings or treatments as of {bundle.chart_state.as_of}.</p>
      {:else}
        <ul class="list">
          {#each bundle.chart_state.teeth as tooth (tooth.tooth)}
            <li data-testid="bundle-chart-tooth" data-tooth={tooth.tooth}>
              <strong>Tooth #{tooth.tooth}</strong> ({tooth.presence})
              {#if tooth.layers.length > 0}
                — {tooth.layers.map((layer) => `${layer.legend} ${layer.label ?? layer.kind}${layer.surfaces.length > 0 ? ` [${layer.surfaces.join('')}]` : ''}`).join('; ')}
              {/if}
            </li>
          {/each}
          {#each bundle.chart_state.regions as region (region.region_kind + (region.region ?? ''))}
            <li data-testid="bundle-chart-region">
              <strong>{region.region ?? region.region_kind}</strong>
              — {region.layers.map((layer) => `${layer.legend} ${layer.label ?? layer.kind}`).join('; ')}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section data-testid="bundle-notes">
      <h3>Clinical notes ({bundle.notes.length})</h3>
      {#if bundle.notes.length === 0}
        <p class="muted" data-testid="bundle-notes-empty">No clinical notes match this record.</p>
      {:else}
        <ul class="list">
          {#each bundle.notes as note (note.id)}
            <li data-testid="bundle-note-row" data-note-id={note.id}>
              <div class="row-head">
                <strong>{note.author_name}</strong>
                <span class="muted mono">{note.recorded_at}</span>
                {#if note.teeth.length > 0}
                  <span class="muted">Teeth: {note.teeth.join(', ')}</span>
                {/if}
                {#if note.signed !== null}
                  <span class="muted">Signed by {note.signed.signer_name} ({note.signed.signed_at})</span>
                {:else}
                  <span class="muted">Unsigned</span>
                {/if}
              </div>
              <p class="body">{note.body}</p>
              {#if note.revisions.length > 1}
                <p class="muted">{note.revisions.length} revisions recorded</p>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section data-testid="bundle-radiographs">
      <h3>Radiographs &amp; images ({bundle.radiographs.length})</h3>
      {#if bundle.radiographs.length === 0}
        <p class="muted" data-testid="bundle-radiographs-empty">No radiographs or images match this record.</p>
      {:else}
        <table>
          <thead>
            <tr>
              <th>Kind</th>
              <th>Teeth</th>
              <th>Acquired</th>
              <th>Provider</th>
              <th>File</th>
              <th>Checksum</th>
            </tr>
          </thead>
          <tbody>
            {#each bundle.radiographs as doc (doc.id)}
              <tr data-testid="bundle-radiograph-row" data-document-id={doc.id}>
                <td data-field="kind">{documentKindLabel(doc.kind)}</td>
                <td data-field="teeth">{doc.teeth.length > 0 ? doc.teeth.join(', ') : '—'}</td>
                <td class="mono" data-field="acquired">{doc.acquired_on ?? '—'}</td>
                <td data-field="provider">{doc.provider_name ?? '—'}</td>
                <td class="mono" data-field="path">{doc.relative_path}</td>
                <td class="mono" data-field="checksum">{doc.checksum.slice(0, 12)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>

    <section data-testid="bundle-consents">
      <h3>Consents ({bundle.consents.length}) &amp; medical history acknowledgments ({bundle.acknowledgments.length})</h3>
      {#if bundle.consents.length === 0 && bundle.acknowledgments.length === 0}
        <p class="muted" data-testid="bundle-consents-empty">No signed consent forms or acknowledgments on file.</p>
      {:else}
        <ul class="list">
          {#each bundle.consents as consent (consent.id)}
            <li data-testid="bundle-consent-row" data-consent-id={consent.id}>
              <strong>{formTypeLabel(consent.form_type)}</strong> — {consentDetail(consent)}
              <span class="muted"> · Filed by {consent.filed_by_name} from {consent.filed_from}</span>
            </li>
          {/each}
          {#each bundle.acknowledgments as ack (ack.id)}
            <li data-testid="bundle-acknowledgment-row" data-acknowledgment-id={ack.id}>
              <strong>Medical history acknowledgment</strong> — Signed by {ack.signer_name} on {ack.signed_on}
              <span class="muted"> · Recorded by {ack.recorded_by_name} ({ack.acknowledged_at}){ack.note ? ` · ${ack.note}` : ''}</span>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section data-testid="bundle-claims">
      <h3>Claims ({bundle.claims.length})</h3>
      {#if bundle.claims.length === 0}
        <p class="muted" data-testid="bundle-claims-empty">No claims match this record.</p>
      {:else}
        <table>
          <thead>
            <tr>
              <th>Carrier / Plan</th>
              <th>Status</th>
              <th>Submitted</th>
              <th>Fee</th>
              <th>Allowed</th>
              <th>Paid</th>
              <th>Lines</th>
            </tr>
          </thead>
          <tbody>
            {#each bundle.claims as claim (claim.claim_id)}
              <tr data-testid="bundle-claim-row" data-claim-id={claim.claim_id}>
                <td data-field="carrier">{claim.carrier} · {claim.plan}</td>
                <td data-field="status">{claimStatusLabel(claim.status)}</td>
                <td class="mono" data-field="submitted">{claim.submitted_at ?? '—'}</td>
                <td class="tnum" data-field="fee">{dollars(claim.fee_cents)}</td>
                <td class="tnum" data-field="allowed">{dollars(claim.allowed_cents)}</td>
                <td class="tnum" data-field="paid">{dollars(claimPaidCents(claim))}</td>
                <td data-field="lines">
                  {claim.lines.map((line) => `${line.code}${line.tooth ? ` #${line.tooth}` : ''} (${line.service_date})`).join(', ')}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>

    <section data-testid="bundle-audit-trail">
      <h3>Audit trail ({bundle.audit_trail.length})</h3>
      {#if bundle.audit_trail.length === 0}
        <p class="muted" data-testid="bundle-audit-empty">No audit events recorded.</p>
      {:else}
        <table>
          <thead>
            <tr>
              <th>When</th>
              <th>User</th>
              <th>Kind</th>
              <th>Action</th>
              <th>Record</th>
              <th>Detail</th>
              <th>Outcome</th>
            </tr>
          </thead>
          <tbody>
            {#each bundle.audit_trail as entry (entry.key)}
              <tr data-testid="bundle-audit-row" data-kind={entry.kind} data-action={entry.action}>
                <td class="mono" data-field="when">{entry.occurred_at_local}</td>
                <td data-field="user">{entry.user_name}</td>
                <td data-field="kind">{sentenceWords(entry.kind)}</td>
                <td class="mono" data-field="action">{entry.action}</td>
                <td data-field="record">{auditTableLabel(entry.target_table)}</td>
                <td data-field="detail">
                  {#if entry.field !== null}
                    {sentenceWords(entry.field)}: {entry.before ?? '—'} → {entry.after ?? '—'}
                  {:else if entry.reason !== null}
                    {entry.reason}
                  {:else if entry.permission !== null}
                    Missing {permissionLabel(entry.permission)}
                  {:else}
                    —
                  {/if}
                </td>
                <td data-field="outcome">{entry.outcome}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>

    <div class="foot">
      <p class="keys muted">
        <kbd>j</kbd>/<kbd>k</kbd> Procedure · <kbd>Enter</kbd> Focus procedure · <kbd>Esc</kbd> Close
      </p>
    </div>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 5vh 16px 16px;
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
    max-height: calc(100vh - 8vh - 16px);
    overflow: auto;
    padding: 0 20px 20px;
    background: var(--surface);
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
    padding: 16px 0 8px;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 18px 0 6px;
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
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
  }

  .action {
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 6px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
    vertical-align: top;
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }

  tr.highlighted td {
    background: var(--hairline);
  }

  .list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .list li {
    padding: 6px 0;
    border-bottom: 1px solid var(--hairline);
  }

  .row-head {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: baseline;
  }

  .body {
    margin: 4px 0 0;
    white-space: pre-wrap;
  }

  .foot {
    margin-top: 16px;
    padding-top: 10px;
    border-top: 1px solid var(--hairline);
  }

  .keys {
    margin: 0;
  }

  .muted {
    color: var(--secondary);
  }

  @media print {
    :global(.app-shell:has(> [data-print-host]) > :not([data-print-host])) {
      display: none;
    }

    .layer {
      position: static;
      padding: 0;
    }

    .scrim,
    .head-actions,
    .foot {
      display: none;
    }

    .panel {
      width: 100%;
      max-height: none;
      overflow: visible;
      border: 0;
      box-shadow: none;
      padding: 0;
    }

    tr.highlighted td {
      background: transparent;
    }
  }
</style>
