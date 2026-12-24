<script>
  import { renderProse } from "../panes/markdown.js";
  import { briefMeta } from "./brief.js";

  const BRIEF_LINES = 8;

  /** @type {{brief?: import("./brief.js").SessionBrief, now: number}} */
  let { brief, now } = $props();

  let shown = $derived(briefMeta(brief, now));
  let text = $derived(shown?.text ?? "");
  let html = $derived(renderProse(text));
  let expanded = $state(false);
  let overflows = $state(false);
  /** @type {HTMLDivElement | undefined} */
  let prose = $state();

  function measure() {
    if (!prose || prose.clientWidth === 0) return;
    const lineHeight = parseFloat(getComputedStyle(prose).lineHeight);
    if (!lineHeight) return;
    overflows = prose.scrollHeight > lineHeight * BRIEF_LINES + 1;
    if (!overflows) expanded = false;
  }

  $effect(() => {
    if (!prose || !(brief?.plainText ? text : html)) {
      overflows = false;
      expanded = false;
      return;
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(prose);
    return () => observer.disconnect();
  });
</script>

{#if shown}
  <details class="brief" open ontoggle={measure}>
    <summary>Brief {#if shown.meta}<span class="meta">{shown.meta}</span>{/if}</summary>
    {#if brief?.plainText}
      <div
        class="prose plain"
        class:clamped={!expanded}
        class:faded={overflows && !expanded}
        style:--brief-lines={BRIEF_LINES}
        bind:this={prose}>{text}</div>
    {:else}
      <div
        class="prose"
        class:clamped={!expanded}
        class:faded={overflows && !expanded}
        style:--brief-lines={BRIEF_LINES}
        bind:this={prose}>{@html html}</div>
    {/if}
    {#if overflows}
      <button type="button" class="more" aria-expanded={expanded} onclick={() => (expanded = !expanded)}>
        {expanded ? "Show less" : "Show more"}
      </button>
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

  /* flow-root keeps child top margins inside scrollHeight across clamped and expanded states. */
  .prose {
    display: flow-root;
    font: 400 calc(14px * var(--ui-scale)) / 1.5 var(--font-display);
  }

  .prose.clamped {
    max-height: calc(var(--brief-lines) * 1.5em);
    overflow: hidden;
  }

  .prose.faded {
    -webkit-mask-image: linear-gradient(to bottom, #000 calc(100% - 2.5em), transparent);
    mask-image: linear-gradient(to bottom, #000 calc(100% - 2.5em), transparent);
  }

  .more {
    margin-top: var(--space-2);
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
    font: var(--machine-xs);
    color: var(--text-muted);
  }

  .more:hover {
    color: var(--text-primary);
    text-decoration: underline;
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
