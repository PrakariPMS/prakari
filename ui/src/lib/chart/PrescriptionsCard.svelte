<script lang="ts">
  import type { PrescriptionPayload } from '../api/types';
  import { shortDate } from '../time';

  type Props = {
    prescriptions: PrescriptionPayload[];
  };

  let { prescriptions }: Props = $props();
</script>

<section class="panel-card prescriptions" data-testid="prescriptions-card" aria-labelledby="prescriptions-title">
  <h2 class="panel-title" id="prescriptions-title">Prescriptions</h2>
  {#if prescriptions.length === 0}
    <p class="none" data-testid="prescriptions-none">None</p>
  {:else}
    <ul class="rx-list" data-testid="prescriptions-list">
      {#each prescriptions as rx (rx.id)}
        <li class="rx-item" data-testid="prescription-row" data-prescription-id={rx.id}>
          <div class="rx-head">
            <span class="rx-drug" data-testid="prescription-drug">{rx.drug_name} {rx.strength}</span>
            {#if rx.dea_schedule !== null}
              <span class="pill" data-kind="warning" data-testid="prescription-controlled">Schedule {rx.dea_schedule}</span>
            {/if}
          </div>
          <p class="rx-meta" data-testid="prescription-meta">
            {shortDate(rx.written_on)} · {rx.prescriber_name} · {rx.quantity} · {rx.refills === 1 ? '1 refill' : `${rx.refills} refills`}
          </p>
          <p class="rx-directions">{rx.directions}</p>
          {#if rx.allergy_override_reason !== null}
            <p class="rx-safety" data-testid="prescription-override">
              Allergy override ({rx.allergy_override_allergen}{#if rx.allergy_override_reaction} — {rx.allergy_override_reaction}{/if}): {rx.allergy_override_reason}
            </p>
          {/if}
          {#if rx.pregnancy_warning_acknowledged && rx.pregnancy_warning_text !== null}
            <p class="rx-safety" data-testid="prescription-pregnancy">
              Pregnancy risk acknowledged: {rx.pregnancy_warning_text}
            </p>
          {/if}
          {#if rx.annotations.length > 0}
            <ul class="rx-annotations" data-testid="prescription-annotations">
              {#each rx.annotations as annotation (annotation.id)}
                <li data-testid="prescription-annotation">
                  <span class="ann-note">{annotation.note}</span>
                  <span class="ann-by"> — {annotation.annotated_by_name}</span>
                </li>
              {/each}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .none {
    margin: 0;
    color: var(--muted);
  }

  .rx-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .rx-item {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .rx-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .rx-drug {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .rx-meta,
  .rx-directions,
  .rx-safety {
    margin: 0;
    font-size: var(--text-sm);
    line-height: 16px;
    overflow-wrap: anywhere;
  }

  .rx-meta {
    color: var(--secondary);
  }

  .rx-directions {
    color: var(--ink);
  }

  .rx-safety {
    color: var(--secondary);
  }

  .rx-annotations {
    margin: var(--space-1) 0 0;
    padding: var(--space-1) 0 0 var(--space-2);
    list-style: none;
    border-left: 2px solid var(--hairline);
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: var(--text-sm);
    line-height: 16px;
  }

  .ann-by {
    color: var(--muted);
  }
</style>
