<script lang="ts">
  import type { PracticeExportPayload } from './api/types';
  import { formatCents } from './menu/ledger';

  type Props = {
    bundle: PracticeExportPayload;
    ondownload: () => void;
    onclose: () => void;
  };

  let { bundle, ondownload, onclose }: Props = $props();

  const sections = $derived([
    { key: 'patients', label: 'Patients', value: bundle.counts.patients },
    { key: 'guardians', label: 'Guardians & contacts', value: bundle.counts.guardians },
    { key: 'coverages', label: 'Insurance coverages', value: bundle.counts.coverages },
    { key: 'appointments', label: 'Appointments', value: bundle.counts.appointments },
    { key: 'treatment_plans', label: 'Treatment plans', value: bundle.counts.treatment_plans },
    { key: 'procedures', label: 'Procedures', value: bundle.counts.procedures },
    { key: 'clinical_notes', label: 'Clinical notes', value: bundle.counts.clinical_notes },
    { key: 'perio_exams', label: 'Periodontal exams', value: bundle.counts.perio_exams },
    { key: 'medical_history_entries', label: 'Medical history entries', value: bundle.counts.medical_history_entries },
    { key: 'consents', label: 'Signed consents', value: bundle.counts.consents },
    { key: 'prescriptions', label: 'Prescriptions', value: bundle.counts.prescriptions },
    { key: 'referrals', label: 'Referrals', value: bundle.counts.referrals },
    { key: 'journal_entries', label: 'Ledger journal entries', value: bundle.counts.journal_entries },
    { key: 'journal_lines', label: 'Ledger journal lines', value: bundle.counts.journal_lines },
    { key: 'documents', label: 'Images & documents', value: bundle.counts.documents },
    { key: 'imported_claims', label: 'Historical reference claims', value: bundle.counts.imported_claims },
    { key: 'tables', label: 'SQLite tables in data dictionary', value: bundle.tables.length },
  ]);
</script>

<div class="layer" data-testid="export-card" role="dialog" aria-label="Practice export">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="export-title">Practice export · {bundle.practice_name}</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    <p class="meta muted" data-testid="export-meta">
      Export {bundle.export_id} · {bundle.exported_at} · Format: {bundle.format}
    </p>
    <p class="status" data-testid="export-reconciled" data-ok={bundle.reconciliation_ok ? 'true' : 'false'}>
      {bundle.reconciliation_ok ? 'Reconciled' : 'Reconciliation discrepancy'} · {bundle.ledger_balanced ? 'Ledger balanced' : 'Ledger unbalanced'}
    </p>
    <p class="muted" data-testid="export-ledger-tie">
      Accounts receivable: {formatCents(bundle.receivable_cents)} · A/R aging report: {formatCents(bundle.ar_report_cents)} · Manifest rows: {bundle.documents_manifest.length}
    </p>

    <h3>Included record sets</h3>
    <table data-testid="export-counts-table">
      <tbody>
        {#each sections as row (row.key)}
          <tr>
            <td>{row.label}</td>
            <td data-testid={`export-count-${row.key}`}>{row.value}</td>
          </tr>
        {/each}
      </tbody>
    </table>

    <div class="actions">
      <button class="download" type="button" data-testid="export-download-dictionary" onclick={ondownload}>
        Download data dictionary (dictionary.md)
      </button>
    </div>
    <p class="keys muted"><kbd>d</kbd> Download data dictionary · <kbd>Esc</kbd> Close card</p>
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
    padding: 8vh 16px 16px;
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
    width: min(760px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 0 8px;
  }

  h2 {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 650;
  }

  h3 {
    margin: 16px 0 6px;
    font-size: var(--text-sm);
    font-weight: 650;
    text-transform: uppercase;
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

  p {
    margin: 0;
  }

  .meta {
    margin-bottom: 6px;
  }

  .status {
    margin: 6px 0 4px;
    font-weight: 650;
  }

  .muted {
    color: var(--secondary);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  td {
    padding: 4px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  td:last-child {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .actions {
    margin-top: 14px;
  }

  .download {
    padding: 6px 12px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 600;
    cursor: pointer;
  }

  .keys {
    margin-top: 14px;
  }
</style>
