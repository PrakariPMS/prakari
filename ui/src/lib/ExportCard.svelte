<script lang="ts">
  import type { PracticeExportPayload } from './api/types';
  import OverlayCard from './OverlayCard.svelte';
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
    { key: 'tables', label: 'Record tables in data dictionary', value: bundle.tables.length },
  ]);
</script>

<OverlayCard
  testid="export-card"
  ariaLabel="Practice export"
  title={`Practice export · ${bundle.practice_name}`}
  titleTestid="export-title"
  width="760px"
  headAlign="center"
  {onclose}
>
    <p class="meta muted" data-testid="export-meta">
      Export {bundle.export_id} · {bundle.exported_at} · Format: {bundle.format}
    </p>
    <p class="status" data-testid="export-reconciled" data-ok={bundle.reconciliation_ok ? 'true' : 'false'}>
      {bundle.reconciliation_ok ? 'Reconciled' : 'Reconciliation discrepancy'} · {bundle.ledger_balanced ? 'Ledger balanced' : 'Ledger unbalanced'}
    </p>
    <p class="muted" data-testid="export-ledger-tie">
      Accounts receivable: {formatCents(bundle.receivable_cents)} · A/R aging report: {formatCents(bundle.ar_report_cents)} · Documents indexed: {bundle.documents_manifest.length}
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
        Download data dictionary <kbd>d</kbd>
      </button>
    </div>
    <p class="keys muted"><kbd>Esc</kbd> Close</p>
</OverlayCard>

<style>
  h3 {
    margin: 16px 0 6px;
    font-size: var(--text-sm);
    font-weight: 650;
    text-transform: uppercase;
    color: var(--secondary);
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

  td {
    padding: 4px 8px;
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
