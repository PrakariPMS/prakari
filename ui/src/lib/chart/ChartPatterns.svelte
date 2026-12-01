<script lang="ts"></script>

<svg class="patterns"width="0" height="0" aria-hidden="true" focusable="false">
  <defs>
    <pattern id="pat-planned" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
      <rect width="6" height="6" style="fill: var(--pat-planned-bg); fill-opacity: 0.7"></rect>
      <line x1="0" y1="0" x2="0" y2="6" style="stroke: var(--hatch-planned); stroke-width: 1.7"></line>
    </pattern>
    <pattern id="pat-cond" width="6" height="6" patternUnits="userSpaceOnUse">
      <rect width="6" height="6" style="fill: var(--pat-cond-bg); fill-opacity: 0.85"></rect>
      <circle cx="3" cy="3" r="1.25" style="fill: var(--cond-dot)"></circle>
    </pattern>
  </defs>
</svg>

<style>
  .patterns {
    position: absolute;
    pointer-events: none;
  }
</style>
