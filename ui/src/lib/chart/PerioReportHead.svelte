<script lang="ts">
  type Props = {
    lines: readonly string[];
  };

  let { lines }: Props = $props();
</script>

<header class="report" data-testid="perio-report">
  {#each lines as line, index (index)}
    <p class:title={index === 0} data-testid="perio-report-line">{line}</p>
  {/each}
</header>

<style>
  .report {
    display: none;
  }

  @media print {
    .report {
      display: block;
      padding: 0 0 6px;
      color: #000;
    }

    p {
      margin: 0;
      font-size: 11px;
      line-height: 14px;
    }

    .title {
      font-size: 16px;
      font-weight: 700;
      line-height: 20px;
    }
  }
</style>
