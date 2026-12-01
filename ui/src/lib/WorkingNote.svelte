<script lang="ts">
  type Props = {
    testid: string;
    text?: string;
  };

  let { testid, text = 'Loading…' }: Props = $props();
</script>

<p class="working" data-testid={testid} role="status">{text}</p>

<style>
  .working {
    margin: 0;
    font-size: 12px;
    color: var(--muted);
    opacity: 0;
    animation: working-in 120ms ease-out 150ms forwards;
  }

  @keyframes working-in {
    to {
      opacity: 1;
    }
  }
</style>
