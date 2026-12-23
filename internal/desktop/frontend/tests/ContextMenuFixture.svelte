<script>
  import { onMount } from "svelte";
  import ContextMenu from "../src/lib/shell/ContextMenu.svelte";
  import { mount } from "../src/lib/xterm.js";

  let host;
  let field = $state("");

  onMount(() => {
    window.written = [];
    const started = mount(host, {
      input: { write: (data) => window.written.push(data), reply: () => {}, take: () => {}, held: () => true },
    });
    window.selectTerminal = () => started.term.selectAll();
    window.terminalSelection = () => started.term.getSelection();
    started.term.write("output");

    // Registered after the menu's own listener, so it reads the verdict.
    window.defaults = { prevented: 0, allowed: 0 };
    window.addEventListener("contextmenu", (event) => {
      window.defaults[event.defaultPrevented ? "prevented" : "allowed"]++;
    });
    return () => started.dispose();
  });
</script>

<div class="page">
  <input id="field" aria-label="Field" bind:value={field} />
  <p id="prose">Some prose to select.</p>
  <a id="link" href="https://example.com/doc">A document</a>
  <div data-document-source="notes/find.md">
    <a id="doc-link" href="child.md">A relative document</a>
  </div>
  <a id="orphan-link" href="child.md">A relative document with no pane</a>
  <div id="chrome">Inert chrome</div>
  <a id="claimed" href="https://example.com/claimed" oncontextmenu={(event) => event.preventDefault()}>Claims its own click</a>
  <div id="terminal" bind:this={host}></div>
</div>

<ContextMenu />

<style>
  .page {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px;
  }

  #terminal {
    height: 160px;
  }
</style>
