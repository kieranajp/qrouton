<script>
  import { onMount } from "svelte";
  import Dialog from "../assembly/Dialog.svelte";
  import Button from "../core/Button.svelte";
  import CapsLabel from "../core/CapsLabel.svelte";
  import TextField from "../forms/TextField.svelte";
  import { forgetHost } from "./calls.js";
  import Question from "./Question.svelte";
  import { machine, THIS_COMPUTER } from "./machine.svelte.js";

  const machines = machine();
  let view = $derived(machines.view);
  // The dialog takes the focus whenever this changes, and every event replaces the view.
  let busy = $derived(view.connecting);
  let host = $state("");
  /** @type {HTMLElement} */
  let front;
  const focusHost = () => front.querySelector("input")?.focus();
  // An attempt takes the focus, and a question may take it away with itself.
  $effect(() => {
    if (!busy) focusHost();
  });

  // The button goes with its row, and would take the keyboard with it.
  function forget(name) {
    focusHost();
    forgetHost(name);
  }

  onMount(() => {
    // Whatever this opened over needs its keys back.
    const layers = [...document.querySelectorAll(".layer, .lost")].filter((layer) => !front.contains(layer));
    const beneath = /** @type {HTMLElement | undefined} */ (layers.at(-1));
    return () => beneath?.focus();
  });
</script>

<div class="front" role="dialog" aria-label="Connect to another machine" bind:this={front}>
  <Dialog
    compact
    secondary={view.connecting ? "Cancel" : "Close"}
    primary="Connect"
    status={machines.status}
    {busy}
    cancellable
    canAdvance={Boolean(host.trim())}
    onSecondary={machines.dismiss}
    onPrimary={() => machines.connect(host.trim())}
    onEscape={machines.dismiss}>
    {#if view.connecting && view.question}<Question />{/if}
    <TextField
      label="Host"
      bind:value={host}
      valueVoice="literal"
      placeholder="forge"
      help="Any name ssh accepts. Run qrouton possess there first."
      disabled={view.connecting}
      spellcheck="false"
      autocapitalize="off" />
    {#if machines.error}<p class="error" role="alert">{machines.error}</p>{/if}
    <CapsLabel>Machines</CapsLabel>
    <ul>
      {#each ["", ...view.recent] as name (name)}
        <li>
          <span class="name">{name || THIS_COMPUTER}</span>
          {#if name === view.host}
            <span class="current">Current</span>
          {:else}
            <Button variant="secondary" size="sm" disabled={view.connecting} aria-label="Connect to {name || THIS_COMPUTER.toLowerCase()}" onclick={() => machines.connect(name)}>Connect</Button>
          {/if}
          {#if name}
            <Button variant="ghost" size="sm" disabled={view.connecting} aria-label="Forget {name}" onclick={() => forget(name)}>Forget</Button>
          {/if}
        </li>
      {/each}
    </ul>
  </Dialog>
</div>

<style>
  /* Over the lost-link screen and the raised titlebar. */
  .front {
    position: relative;
    z-index: 40;
  }

  .error {
    margin: 0;
    font: var(--machine-sm);
    color: var(--state-failed);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: calc(8px * var(--ui-scale));
    padding: calc(6px * var(--ui-scale)) 0;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    font: var(--machine-md);
    color: var(--text-primary);
  }

  .current {
    font: var(--machine-sm);
    color: var(--text-muted);
  }
</style>
