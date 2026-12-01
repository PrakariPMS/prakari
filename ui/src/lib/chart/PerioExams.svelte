<script lang="ts">
  import type { PerioExamPayload, PerioExamSummaryPayload } from '../api/types';
  import { carriedFromLabel, defaultExam, describeExam, examBadges, examHeading, newExamLabel, splitExams } from './examLabel';

  type Props = {
    exams: PerioExamSummaryPayload[];
    showErrors?: boolean;
    shown: PerioExamPayload | null;
    takingReadings: boolean;
    newExamDate: string;
    onpick: (examId: string | null) => void;
  };

  let { showErrors = $bindable(false), exams, shown, takingReadings, newExamDate, onpick }: Props = $props();

  const split = $derived(splitExams(exams, showErrors));
  const hasDefaultExam = $derived(defaultExam(exams, newExamDate) !== undefined);
  const heading = $derived(
    examHeading(
      shown?.exam_on ?? null,
      newExamDate,
      examBadges(exams.find((exam) => exam.id === shown?.id), carriedFromLabel(shown), shown?.bone_loss_pct ?? null),
    ),
  );
</script>

<section class="exams" data-testid="perio-exams" data-readonly={takingReadings ? 'false' : 'true'}>
  <h3 class="heading" data-testid="perio-exam-date">{heading}</h3>
  {#if !takingReadings}
    <span class="badge" data-testid="perio-readonly">Read-only</span>
  {/if}
  <div class="picker" role="group" aria-label="Perio exams">
    {#if !hasDefaultExam}
      <button
        type="button"
        data-testid="perio-exam-new"
        aria-pressed={shown === null}
        onclick={() => onpick(null)}
      >
        {newExamLabel(newExamDate)}
      </button>
    {/if}
    {#each split.visible as exam (exam.id)}
      <button
        type="button"
        data-testid="perio-exam"
        data-exam-id={exam.id}
        data-exam-on={exam.exam_on}
        data-takes-readings={exam.takes_readings ? 'true' : 'false'}
        aria-pressed={shown?.id === exam.id}
        onclick={() => onpick(exam.id)}
      >
        {describeExam(exam)}
      </button>
    {/each}
    {#if split.errorCount > 0}
      <button type="button" data-testid="perio-exam-errors" aria-expanded={showErrors} onclick={() => showErrors = !showErrors}>
        {split.errorCount} entered in error
      </button>
    {/if}
  </div>
</section>

<style>
  .exams {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    padding: 4px 4px 0;
  }

  .heading {
    margin: 0;
    font-size: 13px;
    font-weight: 700;
  }

  .badge {
    padding: 1px 6px;
    border: 1px solid var(--hairline);
    border-radius: 3px;
    color: var(--ghost);
    font-size: 11px;
  }

  .picker {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-left: auto;
  }

  .picker button {
    padding: 2px 8px;
    border: 1px solid var(--hairline);
    border-radius: 3px;
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 11px;
    cursor: pointer;
  }

  .picker button[aria-pressed='true'] {
    border-color: var(--ink);
    font-weight: 700;
  }
</style>
