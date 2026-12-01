<script lang="ts">
  import type { FamilyStatementPayload, LedgerPayload } from './api/types';
  import { familyStatementDocument, statementDocument } from './menu/statement';

  type Props = {
    ledger: LedgerPayload;
    familyStatement?: FamilyStatementPayload | null;
    name: string;
    officeName: string;
    timeZone: string;
    today: string;
  };

  let { ledger, familyStatement = null, name, officeName, timeZone, today }: Props = $props();

  const document = $derived(
    familyStatement !== null
      ? familyStatementDocument(familyStatement, officeName, timeZone)
      : statementDocument(ledger, name, officeName, timeZone, today),
  );
</script>

<div class="statement" data-testid="statement">
  <h2 data-testid="statement-title">{document.title}</h2>
  <p data-testid="statement-office">{document.office}</p>
  <p data-testid="statement-for">{document.forWhom}</p>
  <p data-testid="statement-date">{document.date}</p>
  {#each document.members as member (member.patientId)}
    <div data-testid="statement-member" data-patient-id={member.patientId}>
      <span data-field="patient">{member.name}</span>
      <span data-field="balance">{member.balance}</span>
      <span data-field="awaiting-insurance">{member.awaitingInsurance}</span>
      <span data-field="due">{member.due}</span>
    </div>
  {/each}
  {#each document.rows as row (row.key)}
    <div data-testid="statement-row">
      <span data-field="date">{row.date}</span>
      {#if row.patient !== ''}
        <span data-field="patient">{row.patient}</span>
      {/if}
      <span data-field="kind">{row.kind}</span>
      {#if row.description !== ''}
        <span data-field="description">{row.description}</span>
      {/if}
      <span data-field="code">{row.code}</span>
      <span data-field="tooth">{row.tooth}</span>
      <span data-field="tender">{row.tender}</span>
      <span data-field="amount">{row.amount}</span>
      <span data-field="state">{row.state}</span>
    </div>
  {/each}
  <p data-testid="statement-due">{document.due}</p>
  {#if document.estimate !== null}
    <p data-testid="statement-estimate">{document.estimate}</p>
  {/if}
  {#if document.insurance !== null}
    <p data-testid="statement-insurance">{document.insurance}</p>
  {/if}
  {#each document.claims as claim (claim.id)}
    <p data-testid="statement-claim">{claim.text}</p>
  {/each}
  {#if document.writeOff !== null}
    <p data-testid="statement-write-off">{document.writeOff}</p>
  {/if}
  {#if document.writeOffEstimate !== null}
    <p data-testid="statement-write-off-estimate">{document.writeOffEstimate}</p>
  {/if}
  <p data-testid="statement-balance">{document.balance}</p>
  {#if document.credit !== null}
    <p data-testid="statement-credit">{document.credit}</p>
  {/if}
</div>

<style>
  .statement {
    display: none;
  }

  @media print {
    .statement {
      display: block;
    }
  }
</style>
