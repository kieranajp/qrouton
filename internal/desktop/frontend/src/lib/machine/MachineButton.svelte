<script>
  import Button from "../core/Button.svelte";
  import { machine, THIS_COMPUTER } from "./machine.svelte.js";

  const machines = machine();
</script>

{#if machines.notice}<span class="notice" role="status">{machines.notice}</span>{/if}
<Button
  variant={machines.view.host ? "outline" : "ghost"}
  size="sm"
  title="Connect to another machine"
  onclick={machines.show}>{machines.view.host || THIS_COMPUTER}</Button>

<style>
  .notice {
    align-self: center;
    max-width: calc(280px * var(--ui-scale));
    font: var(--machine-xs);
    color: var(--text-secondary);
  }
</style>
