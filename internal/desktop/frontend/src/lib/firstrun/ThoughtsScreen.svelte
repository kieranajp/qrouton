<script>
  import Button from "../core/Button.svelte";
  import TextField from "../forms/TextField.svelte";
  import { machine } from "../machine/machine.svelte.js";

  /** @type {{thoughts?: string, derived?: string, error?: string, onChoose?: () => void}} */
  let { thoughts = $bindable(""), derived = "", error = "", onChoose } = $props();
  const machines = machine();
</script>

<h1>Where should thoughts go?</h1>

<p>
  Each session writes its research, specs and plans here as plain Markdown, so Obsidian or any
  editor can open the folder. An existing Obsidian vault works too.
</p>

<TextField bind:value={thoughts} valueVoice="literal">
  {#snippet trailing()}
    {#if !machines.view.host}<Button variant="secondary" onclick={onChoose}>Choose…</Button>{/if}
  {/snippet}
</TextField>

{#if error}
  <p class="help failed">{error}</p>
{:else}
  <p class="help">
    Default is <span class="path">{derived}</span>, inside the sessions folder.
  </p>
{/if}
<p class="help">Folders shared with a team, such as one Syncthing syncs, are set up in Settings.</p>

<style>
  h1 {
    margin: 0;
    font: var(--display-md);
    letter-spacing: var(--display-tracking);
    color: var(--text-primary);
  }

  p {
    margin: 0;
    font: var(--machine-md);
    color: var(--text-secondary);
    max-width: 78ch;
  }

  .help {
    font: var(--machine-sm);
  }

  .help.failed {
    color: var(--state-failed);
  }

  .path {
    color: var(--text-primary);
  }
</style>
