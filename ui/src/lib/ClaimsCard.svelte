<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClaimPayload, PatientClaimsPayload } from './api/types';
  import { shortDate } from './time';
  import { CARD_STALE_NOTICE, claimDetail, claimRows, highlightedClaim, problemRows, unclaimedGroups } from './menu/claims';
  import { formatCents } from './menu/ledger';
  import PatientIdentityBanner from './PatientIdentityBanner.svelte';

  type Props = {
    claims: PatientClaimsPayload;
    name: string;
    birthDate?: string | null;
    chartNumber?: string | null;
    highlightedId: string | null;
    stale?: boolean;
    extras?: Snippet<[ClaimPayload]>;
    onclose: () => void;
  };

  let { claims, name, birthDate = null, chartNumber = null, highlightedId, stale = false, extras, onclose }: Props = $props();

  const groups = $derived(unclaimedGroups(claims));
  const rows = $derived(claimRows(claims.claims, highlightedId));
  const shown = $derived(highlightedClaim(claims.claims, highlightedId));
  const detail = $derived(shown === null ? null : claimDetail(shown, claims.claims));
  const problems = $derived(shown === null ? [] : problemRows(shown));
</script>

<div class="layer" data-testid="claims-card" role="dialog" aria-label="Patient claims">
  <button class="scrim" type="button" aria-label="Close" onclick={onclose}></button>
  <div class="panel">
    <div class="head">
      <h2 data-testid="claims-name">{name}</h2>
      <button class="close" type="button" aria-label="Close" onclick={onclose}>×</button>
    </div>
    <PatientIdentityBanner {name} {birthDate} {chartNumber} />
    {#if stale}
      <p class="stale-notice" data-testid="card-stale" role="alert">{CARD_STALE_NOTICE}</p>
    {/if}
    {#if groups.length > 0}
      <h3>Not yet claimed</h3>
      {#each groups as group (group.date)}
        <h4 data-testid="claims-unclaimed-day">{shortDate(group.date)}</h4>
        <table>
          <tbody>
            {#each group.rows as row (row.id)}
              <tr data-testid="claims-unclaimed-row" data-procedure-id={row.id}>
                <td data-field="code">{row.code}</td>
                <td data-field="tooth">{row.tooth}</td>
                <td data-field="surfaces">{row.surfaces}</td>
                <td data-field="provider">{row.provider}</td>
                <td data-field="fee">{row.fee}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/each}
    {/if}
    <h3>Claims</h3>
    {#if rows.length === 0}
      <p class="muted" data-testid="claims-empty">No claims yet.</p>
    {:else}
      <ul class="claims">
        {#each rows as row (row.id)}
          <li data-testid="claim-row" data-claim-id={row.id} data-claim-kind={row.kind} data-highlighted={row.highlighted ? 'true' : 'false'} class:highlighted={row.highlighted}>
            <span data-testid={row.highlighted ? 'claim-summary' : undefined}>{row.summary}</span>
            {#if row.highlighted && shown !== null && detail !== null}
              <div class="detail" data-testid="claim-detail">
                {#if detail.link !== null}<p data-testid="claim-link">{detail.link}</p>{/if}
                {#if detail.kindNote !== null}<p class="muted" data-testid="claim-kind-note">{detail.kindNote}</p>{/if}
                {#if detail.predetermination !== null}<p data-testid="claim-predetermination">{detail.predetermination}</p>{/if}
                {#each detail.predeterminationWarnings as warning (`${warning.procedure_id}:${warning.field}`)}
                  <p class="problem" data-testid="claim-predet-warning" data-severity="warning" data-field={warning.field}>
                    <span class="chip">Warning</span>
                    <span>{warning.message}</span>
                  </p>
                {/each}
                {#each detail.clinicalWarnings as warning (warning.procedureId)}
                  <p class="problem" data-testid="claim-line-warning" data-severity="warning">
                    <span class="chip">Warning</span>
                    <span>{warning.message}</span>
                  </p>
                {/each}
                {#if detail.statusNote !== null}<p class="muted" data-testid="claim-status-note">{detail.statusNote}</p>{/if}
                <table>
                  <thead>
                    <tr>
                      <th>Code</th><th>Tooth</th><th>Surfaces</th><th>Provider</th><th>NPI</th><th>Fee</th>
                      {#if detail.showBilled}<th>Billed</th>{/if}
                      {#if detail.showHeld}<th>Held</th>{/if}
                      {#if detail.showPrimary}<th>Primary paid</th><th>Primary allowed</th>{/if}
                      <th>Allowed</th><th>EOB</th><th>Open</th><th>Expected</th>
                    </tr>
                  </thead>
                  <tbody>
                    {#each detail.lines as line (line.id)}
                      <tr data-testid="claim-line">
                        <td data-field="code">{line.code}</td>
                        <td data-field="tooth">{line.tooth}</td>
                        <td data-field="surfaces">{line.surfaces}</td>
                        <td data-field="provider">{line.provider}</td>
                        <td data-field="npi">{line.npi}</td>
                        <td data-field="fee">{line.fee}</td>
                        {#if detail.showBilled}<td data-field="billed">{line.billed}</td>{/if}
                        {#if detail.showHeld}<td data-field="held">{line.held}</td>{/if}
                        {#if detail.showPrimary}<td data-field="primary-paid">{line.primaryPaid}</td><td data-field="primary-allowed">{line.primaryAllowed}</td>{/if}
                        <td data-field="allowed">{line.allowed}</td>
                        <td data-field="eob">{line.eob}</td>
                        <td data-field="open">{line.open}</td>
                        <td data-field="expected">{#if line.expectedTitle === null}{line.expected}{:else}<span class="basis" data-testid="basis-mark" data-kind="unknown" title={line.expectedTitle} aria-label={line.expectedTitle}>{line.expected}</span>{/if}</td>
                      </tr>
                    {/each}
                  </tbody>
                </table>
                {#if detail.refusal !== null}<p class="refusal" data-testid="claim-refusal">{detail.refusal}</p>{/if}
                <p data-testid="claim-billing">{detail.billing}</p>
                <p data-testid="claim-identifiers">{detail.identifiers}</p>
                {#if detail.attachments !== null}<p data-testid="claim-attachments">{detail.attachments}</p>{/if}
                <div data-testid="claim-extras">
                  {#each problems as problem (problem.id)}
                    <p class="problem" data-testid="claim-problem" data-severity={problem.severity} data-fixable={problem.fixable ? 'true' : 'false'}>
                      <span class="chip" data-testid="claim-problem-label">{problem.label}</span>
                      <span data-testid="claim-problem-text">{problem.text}</span>
                      {#if problem.suggestion !== null}<span class="suggestion" data-testid="claim-problem-suggestion">{problem.suggestion}</span>{/if}
                    </p>
                  {/each}
                  {#if extras}{@render extras(shown)}{/if}
                </div>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    {#if claims.historical_claims.length > 0}
      <h3 data-testid="historical-claims-heading">Historical insurance claims</h3>
      <p class="muted" data-testid="historical-claims-note">Historical reference (cannot be resubmitted)</p>
      <table data-testid="historical-claims-table">
        <thead>
          <tr>
            <th>Date</th>
            <th>Carrier</th>
            <th>Status</th>
            <th>Billed</th>
            <th>Paid</th>
            <th>Patient</th>
            <th>Source</th>
            <th>Note</th>
          </tr>
        </thead>
        <tbody>
          {#each claims.historical_claims as row (row.id)}
            <tr data-testid="historical-claim-row" data-imported-claim-id={row.id}>
              <td data-field="service-date">{shortDate(row.service_date)}</td>
              <td data-field="carrier">{row.carrier_name}</td>
              <td data-field="status">{row.status}</td>
              <td data-field="billed">{formatCents(row.billed_cents)}</td>
              <td data-field="paid">{formatCents(row.paid_cents)}</td>
              <td data-field="patient">{formatCents(row.patient_cents)}</td>
              <td data-field="source">{row.source_system} #{row.source_claim_id}</td>
              <td data-field="note">{row.note ?? '—'}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    <p class="keys muted"><kbd>n</kbd> New claim · <kbd>t</kbd> Attach · <kbd>s</kbd> Submit · <kbd>f</kbd> Fix · <kbd>e</kbd> Post EOB · <kbd>b</kbd> Payer took money back · <kbd>c</kbd> Close · <kbd>r</kbd> Payer refused · <kbd>a</kbd> Amend · <kbd>j</kbd>/<kbd>k</kbd> Move · <kbd>Esc</kbd> Close card</p>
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
    background: rgba(18, 21, 28, 0.35);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(880px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    overflow: auto;
    padding: 0 16px 16px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16);
    font-size: 13px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 0 8px;
  }

  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
  }

  h3,
  h4 {
    margin: 16px 0 6px;
    font-size: 12px;
    font-weight: 650;
    color: var(--secondary);
  }

  h3 {
    text-transform: uppercase;
  }

  h4 {
    margin-top: 10px;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: 20px;
    line-height: 1;
  }

  p {
    margin: 0;
  }

  .stale-notice {
    margin: 0 0 var(--space-3);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--alert-border);
    border-radius: var(--radius-card);
    background: var(--alert-bg);
    color: var(--alert);
    font-weight: 500;
  }

  .keys {
    margin-top: 16px;
  }

  .muted {
    color: var(--secondary);
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th,
  td {
    padding: 4px 8px;
    text-align: left;
    border-bottom: 1px solid var(--hairline);
  }

  .basis[data-kind='unknown'] {
    color: var(--muted);
    font-size: var(--text-sm);
    font-weight: 600;
    border-bottom: 1px dashed var(--muted);
  }

  th {
    color: var(--secondary);
    font-weight: 600;
  }

  .claims {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .claims li {
    padding: 6px 8px;
    border: 1px solid transparent;
    border-radius: 8px;
  }

  .claims li.highlighted {
    border-color: var(--secondary);
    font-weight: 600;
  }

  .detail {
    margin-top: 8px;
    font-weight: 400;
  }

  .detail p {
    margin-top: 6px;
  }

  .problem {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .chip {
    padding: 1px 8px;
    border: 1px solid var(--warn-ink);
    border-radius: 999px;
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-size: 11px;
    font-weight: 650;
  }

  .problem[data-severity='error'] .chip {
    border-width: 2px;
  }

  .suggestion {
    color: var(--secondary);
  }
</style>
