<script>
  import { onMount } from "svelte";
  import Button from "../core/Button.svelte";
  import CapsLabel from "../core/CapsLabel.svelte";
  import { retryLink } from "./calls.js";
  import Question from "./Question.svelte";
  import { machine } from "./machine.svelte.js";

  const machines = machine();
  /** @type {HTMLElement} */
  let layer;

  // The layer takes the keys, not a button, which a key meant for a terminal would press.
  onMount(() => layer.focus());
</script>

<div class="lost" role="alertdialog" aria-label="{machines.view.host} is out of reach" tabindex="-1" bind:this={layer}>
  <div class="card">
    <CapsLabel>{machines.view.host}</CapsLabel>
    <p>{machines.view.lost}</p>
    {#if machines.view.question && !machines.view.connecting}<Question />{/if}
    <div class="ways">
      <Button size="sm" onclick={retryLink}>Retry</Button>
      <Button variant="secondary" size="sm" onclick={() => machines.connect("")}>Use this computer</Button>
      <Button variant="secondary" size="sm" onclick={machines.show}>Another host…</Button>
    </div>
  </div>
</div>

<style>
  /* Over every dialog of the page it covers, and under the titlebar, which still moves the window. */
  .lost {
    position: fixed;
    inset: 0;
    z-index: 35;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--scrim);
    outline: none;
  }

  .card {
    width: calc(560px * var(--ui-scale));
    max-width: 90%;
    max-height: 80%;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: calc(14px * var(--ui-scale));
    padding: calc(22px * var(--ui-scale));
    overflow: auto;
    background: var(--surface-chrome);
    border: 1px solid var(--border-default);
    box-shadow: var(--shadow-menu);
  }

  p {
    margin: 0;
    font: var(--machine-md);
    color: var(--text-primary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .ways {
    display: flex;
    gap: calc(8px * var(--ui-scale));
  }
</style>
