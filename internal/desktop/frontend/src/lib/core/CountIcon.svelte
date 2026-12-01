<script>
  import Icon from "./Icon.svelte";

  /** @type {{count: number, icon: import("./icons.js").IconName, label: string}} */
  let { count, icon, label } = $props();
</script>

<span class="count-icon" role="img" aria-label={label} title={label}>
  <Icon name={icon} inherit /><span class="number">{count}</span>
</span>

<style>
  .count-icon {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: calc(1px * var(--ui-scale));
    white-space: nowrap;
  }

  .count-icon :global(.icon) {
    width: calc(12px * var(--ui-scale));
    height: calc(12px * var(--ui-scale));
  }
</style>
