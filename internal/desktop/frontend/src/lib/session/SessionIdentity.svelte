<script>
  import CountIcon from "../core/CountIcon.svelte";
  import Icon from "../core/Icon.svelte";
  import StageSquare from "../overview/StageSquare.svelte";
  import { stageTone } from "../workflow.js";
  import { repositoryLine, summaryFacts } from "./rail.js";
  let { initials = "", shortcut = "", name = "", repos = [], summary = {}, docs = 0, todos = {}, idle = "", selected = false, context = "", marker = "" } = $props();
  let repository = $derived(repositoryLine(repos));
  let facts = $derived(summaryFacts(summary, docs, idle, todos));
</script>
<div class="identity" class:selected class:running={Boolean(summary.running)}>
    <div class="avatar" class:keyed={shortcut}>
      {shortcut || initials}
    </div>

    <div class="text">
      <div class="title-line"><div class="name">{name}</div>{#if marker}<span class="marker">{marker}</span>{/if}</div>
      <div class="repositories" title={[repository.name, repository.extra].filter(Boolean).join(" ")}>
        {repository.name}{#if repository.extra}<span class="extra">{repository.extra}</span>{/if}
      </div>
      <div class="facts">
        {#each facts as fact, at (fact.kind)}
          <span class="fact {fact.kind}" class:pushed={fact.icon && !facts.slice(0, at).some((earlier) => earlier.icon)} class:worded={!fact.icon && !fact.mark && fact.label} class:marked={fact.stage || fact.active} title={fact.mark ? (fact.title ?? fact.label) : fact.title}>
            {#if fact.mark === "dot"}
              <span class="unread-dot" role="img" aria-label={fact.label}></span>
            {:else if fact.mark === "alert"}
              <span class="alert" role="img" aria-label={fact.label}><Icon name="alert" inherit /></span>
            {:else if fact.icon}
              <CountIcon count={fact.count ?? 0} icon={fact.icon} label={fact.label} />
            {:else if fact.kind === "agents" && fact.stage}
              <span class="stage"><StageSquare tone={stageTone(fact.stage)} done live /></span>
            {:else if fact.kind === "agents" && fact.active}<Icon name="running" />{/if}
            {#if !fact.icon && !fact.mark && fact.label}<span class="label">{fact.label}</span>{/if}
          </span>
        {/each}
      </div>
    </div>
{#if context}<span class="context">{context}</span>{/if}
</div>
<style>
.identity { display:flex; align-items:flex-start; gap:calc(9px * var(--ui-scale)); min-width:0; flex:1; }
.context { font:var(--machine-xs); color:var(--text-muted); overflow-wrap:anywhere; }
  .avatar {
    position: relative;
    width: calc(26px * var(--ui-scale));
    height: calc(26px * var(--ui-scale));
    box-sizing: border-box;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    font: 700 calc(13px * var(--ui-scale)) var(--font-machine);
    background: transparent;
    border: 1px solid var(--border-subtle);
    color: var(--text-faint);
  }

  .identity.running .avatar {
    background: var(--surface-raised);
    border-color: var(--border-default);
    color: var(--text-secondary);
  }

  .identity.selected .avatar {
    background: var(--accent-action);
    border-color: var(--accent-action);
    color: var(--text-on-accent);
  }

  .keyed {
    font: var(--machine-md);
    font-size: calc(10px * var(--ui-scale));
  }

  .text {
    min-width: 0;
    flex: 1;
  }

  .title-line {
    display: flex;
    align-items: baseline;
    gap: calc(8px * var(--ui-scale));
    min-width: 0;
  }

  .marker {
    flex: none;
    margin-left: auto;
    font: var(--machine-xs);
    color: var(--text-muted);
  }

  .name,
  .repositories {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .name {
    min-width: 0;
    font: var(--machine-md);
    font-size: calc(11px * var(--ui-scale));
    line-height: 1.35;
    color: var(--text-secondary);
  }

  .identity.running .name {
    color: var(--text-primary);
  }

  .identity.selected .name {
    font: var(--machine-bold);
    font-size: calc(11px * var(--ui-scale));
    line-height: 1.35;
    color: var(--text-primary);
  }

  .repositories,
  .facts {
    font: var(--machine-xs);
    font-size: calc(9.5px * var(--ui-scale));
    margin-top: 2px;
    color: var(--text-faint);
  }

  .identity.selected .repositories,
  .identity.selected .facts {
    color: var(--text-muted);
  }

  .extra {
    margin-left: 0.5ch;
    color: var(--text-muted);
  }

  .facts {
    display: flex;
    flex-wrap: nowrap;
    column-gap: calc(4px * var(--ui-scale));
    margin-right: calc(-1 * var(--facts-bleed, 0px));
  }

  .fact.pushed {
    margin-left: auto;
  }

  .fact {
    flex: none;
    white-space: nowrap;
    display: inline-flex;
    align-items: center;
    gap: calc(3px * var(--ui-scale));
  }

  /* Only words give way; a mark or a count keeps its width. */
  .fact.worded {
    flex: 0 1 auto;
    min-width: 0;
  }

  .fact.worded.marked {
    min-width: calc(12px * var(--ui-scale));
  }

  .fact.agents > :global(.icon) {
    width: calc(12px * var(--ui-scale));
    height: calc(12px * var(--ui-scale));
  }

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .stage {
    flex: none;
    display: grid;
    place-items: center;
    width: calc(12px * var(--ui-scale));
    height: calc(12px * var(--ui-scale));
  }

  .fact.attention {
    color: var(--attention-needs-you);
  }

  .fact.unread {
    color: var(--attention-unread);
  }

  .unread-dot {
    flex: none;
    width: calc(6px * var(--ui-scale));
    height: calc(6px * var(--ui-scale));
    border-radius: 50%;
    background: currentColor;
  }

  .alert {
    flex: none;
    display: inline-flex;
  }

  .alert :global(.icon) {
    width: calc(12px * var(--ui-scale));
    height: calc(12px * var(--ui-scale));
  }

  .fact.docs {
    color: var(--state-guided);
  }

  .fact.todos {
    color: var(--artifact-todo);
  }

</style>
