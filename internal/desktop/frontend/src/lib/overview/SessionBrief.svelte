<script>
  import { renderProse } from "../panes/markdown.js";
  import { briefMeta } from "./brief.js";

  /** @type {{brief?: import("./brief.js").SessionBrief, now: number}} */
  let { brief, now } = $props();

  let shown = $derived(briefMeta(brief, now));
  let text = $derived(shown?.text ?? "");
  let html = $derived(renderProse(text));
</script>

{#if shown}
  <details class="brief" open>
    <summary>Brief {#if shown.meta}<span class="meta">{shown.meta}</span>{/if}</summary>
    {#if brief?.plainText}
      <div class="prose plain">{text}</div>
    {:else}
      <div class="prose">{@html html}</div>
    {/if}
  </details>
{/if}

<style>
  .brief {
    border-top: 1px solid var(--border-subtle);
    padding: calc(12px * var(--ui-scale)) 0;
    color: var(--text-primary);
    overflow-wrap: anywhere;
  }

  summary {
    cursor: pointer;
    font: var(--instruction);
    letter-spacing: var(--instruction-tracking);
    text-transform: uppercase;
    color: var(--text-muted);
  }

  .meta {
    margin-left: var(--space-2);
    font: var(--machine-xs);
    letter-spacing: normal;
    text-transform: none;
    color: var(--text-faint);
  }

  .prose {
    font: 400 calc(14px * var(--ui-scale)) / 1.5 var(--font-display);
  }

  .prose :global(:is(h1, h2, h3, h4, h5, h6)) {
    font-size: 1em;
    margin: 0.9em 0 0;
  }

  .prose :global(:is(p, ul, ol, blockquote, pre)) {
    margin: 0.4em 0 0;
  }

  .prose :global(:is(ul, ol, blockquote)) {
    padding-left: 1.4em;
  }

  .plain,
  .prose :global(pre) {
    white-space: pre-wrap;
  }
</style>
