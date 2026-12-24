<script>
  import { MODE_LABELS, WINDOW_KINDS } from "./lib/bridge/generated.js";
  import Button from "./lib/core/Button.svelte";
  import ReportReview from "./lib/bugs/ReportReview.svelte";
  import CapsLabel from "./lib/core/CapsLabel.svelte";
  import Icon from "./lib/core/Icon.svelte";
  import CubeMark from "./lib/core/CubeMark.svelte";
  import { dismissible } from "./lib/core/dismiss.js";
  import Dashboard from "./lib/dashboard/Dashboard.svelte";
  import { DASHBOARD_TITLE } from "./lib/dashboard/dashboard.js";
  import { dashboard } from "./lib/dashboard.svelte.js";
  import OverviewPane from "./lib/overview/OverviewPane.svelte";
  import { openTodo } from "./lib/overview/calls.js";
  import SessionSwitcher from "./lib/session/SessionSwitcher.svelte";
  import Rail from "./lib/session/Rail.svelte";
  import Terminal from "./lib/session/Terminal.svelte";
  import ContextMenu from "./lib/shell/ContextMenu.svelte";
  import DocumentIndex from "./lib/shell/DocumentIndex.svelte";
  import Menu from "./lib/shell/Menu.svelte";
  import PaneHeader from "./lib/shell/PaneHeader.svelte";
  import StageMarks from "./lib/shell/StageMarks.svelte";
  import Splitter from "./lib/shell/Splitter.svelte";
  import TabStrip from "./lib/shell/TabStrip.svelte";
  import DockedDocument from "./lib/DockedDocument.svelte";
  import UpdateButton from "./lib/UpdateButton.svelte";
  import Overlay from "./lib/assembly/Overlay.svelte";
  import PickerOverlay from "./lib/assembly/PickerOverlay.svelte";
  import { ADD_KEY } from "./lib/assembly/steps.js";
  import FirstRunOverlay from "./lib/firstrun/FirstRunOverlay.svelte";
  import ConnectDialog from "./lib/machine/ConnectDialog.svelte";
  import LostLink from "./lib/machine/LostLink.svelte";
  import MachineButton from "./lib/machine/MachineButton.svelte";
  import { machine } from "./lib/machine/machine.svelte.js";
  import PlacementOverlay from "./lib/placement/PlacementOverlay.svelte";
  import SettingsOverlay from "./lib/settings/SettingsOverlay.svelte";
  import PresentOverlay from "./lib/panes/PresentOverlay.svelte";
  import { present } from "./lib/panes/present.svelte.js";
  import { conversationPTY, tabPTY } from "./lib/session/services.js";
  import { shell } from "./lib/session/shell.svelte.js";
  import { MAX_SIDEBAR, MIN_HUMAN, MIN_SIDEBAR } from "./lib/layout.js";

  const view = shell();
  const pulls = dashboard();
  const machines = machine();
  let fields = $derived(view.fields);
  let lost = $derived(Boolean(machines.view.lost));
  // An overlay with no way out, or a lost host, leaves only the machine button in reach.
  let raised = $derived(lost || fields.welcoming || (view.assembling && view.gated));

  /** @type {HTMLDivElement} */
  let work;
  /** @type {Rail | undefined} */
  let rail = $state();
  // WebKit leaves focus on a hidden terminal after a click elsewhere, so keys typed on the dashboard would reach it.
  $effect(() => {
    if (view.dashboard && document.activeElement instanceof HTMLElement && work?.contains(document.activeElement)) {
      document.activeElement.blur();
    }
  });
</script>

<div class="session">
  <div class="titlebar" class:raised inert={view.switcher.visible}>
    <div class="identity" inert={raised}>
      <CubeMark size={20} />
      {#if view.dashboard}
        <span class="said">{DASHBOARD_TITLE}</span>
      {:else}
        <div class="anchored" use:dismissible={() => (view.identityOpen = false)}>
          <button
            class="name"
            aria-expanded={view.identityOpen}
            onclick={() => (view.identityOpen = !view.identityOpen)}>
            <span class="said">{fields.identity}</span>
            <span class="caret"><Icon name="menu" /></span>
          </button>
          {#if view.identityOpen}
            <Menu
              items={view.identityMenu}
              width={280}
              offsetY={34}
              onSelect={(item) => view.chose(item)} />
          {/if}
        </div>
      {/if}
    </div>
    <span class="tools">
      <MachineButton />
      {#if !raised}
        <UpdateButton />
        <Button variant="ghost" size="sm" icon="settings" onclick={() => view.openSettings()}>Settings</Button>
      {/if}
    </span>
  </div>

  <div class="panels" inert={view.switcher.visible || lost} bind:clientWidth={view.panels}>
    <Rail
      bind:this={rail}
      sessions={fields.sessions}
      slug={fields.slug}
      stickers={fields.stickers}
      profiles={fields.profiles}
      onOwnership={view.railOwnership}
      onNewSession={() => (view.requested = true)}
      onDismissed={view.handBack}
      size={view.sidebarSize}
      bind:width={view.railMeasured} />

    <Splitter
      size={view.rail || MIN_SIDEBAR}
      min={MIN_SIDEBAR}
      max={MAX_SIDEBAR}
      side="left"
      onResize={view.resizeSidebar}
      onCommit={view.commitSidebar}
      onReset={view.resetSidebar}
      label="Resize the sidebar" />

    {#if view.dashboard}
      <Dashboard
        sessions={fields.sessions}
        onOpen={(slug) => rail?.openSession(slug)}
        onOpenTodo={(slug, path, line) => openTodo((shown) => rail?.openSession(shown), slug, path, line)}
        store={pulls}
        onSettings={view.openSettings} />
    {/if}

    <!-- Hidden rather than unmounted under the dashboard, so the agent terminals keep their scrollback. -->
    <div class="work" class:hidden={view.dashboard} bind:this={work}>
      <div class="agent" class:kept={!view.human}>
        <PaneHeader>
          {#snippet lead()}
            {#if fields.mode === MODE_LABELS.ASSISTANT}
              <span class="assistant-mode">Assistant</span>
              <Button
                variant="cube"
                size="sm"
                disabled={view.escalating}
                onclick={view.escalate}>Escalate</Button>
            {:else}
              <StageMarks stages={fields.stages} live={fields.stagesLive} />
            {/if}
          {/snippet}
          <span class="agent-label"><Icon name="agent" /><CapsLabel tone="dim">Agent</CapsLabel></span>
          {#snippet actions()}
            <DocumentIndex
              count={fields.documents.length}
              open={view.listing}
              onToggle={view.hasDocuments ? () => (view.listing = !view.listing) : undefined}>
              <Menu
                label="Written this session"
                items={view.documentMenu}
                align="right"
                width={320}
                onSelect={(item) => item.path && view.read(item.path)} />
            </DocumentIndex>
          {/snippet}
        </PaneHeader>
        {#if fields.bugReportID}
          <div class="report-action">
            <Button variant="secondary" size="sm" onclick={view.reviewBugReport}>{fields.bugReportLabel}</Button>
          </div>
        {/if}
        {#each view.conversations as row (row.terminal)}
          <Terminal
            id={row.terminal}
            pty={conversationPTY}
            active={row.terminal === fields.terminal}
            focus={view.focusOf(row.terminal)}
            focusEligible={view.focusEligible}
            focusPending={view.focusPendingOf(row.terminal)}
            onFocused={(generation) => view.focused(row.terminal, generation)} />
        {/each}
      </div>

      <Splitter
        size={view.human || view.measured}
        min={MIN_HUMAN}
        max={view.room}
        onResize={view.resize}
        onCommit={view.commit}
        onReset={view.reset}
        label="Resize the shell pane" />

      <div
        class="human"
        class:dragged={view.human}
        style:width={view.human ? view.human + "px" : null}
        bind:clientWidth={view.measured}>
        <TabStrip
          tabs={view.tabs}
          selected={view.selected}
          onSelect={(i) => view.select(view.tabs[i])}
          onClose={(i) => view.close(view.tabs[i])}
          onReorder={view.reorder}
          onNew={view.newShell}
          newLabel="Shell" />
        {#each view.tabs as tab, i (tab.id)}
          <!-- Only a terminal may be Started; a document tab has no process behind it. -->
          {#if tab.kind === WINDOW_KINDS.TERMINAL}
            <Terminal
              id={tab.id}
              pty={tabPTY}
              active={i === view.selected}
              focus={view.focusOf(tab.id)}
              focusEligible={view.focusEligible}
            focusPending={view.focusPendingOf(tab.id)}
              onFocused={(generation) => view.focused(tab.id, generation)} />
          {:else if tab.kind === WINDOW_KINDS.OVERVIEW}
            <OverviewPane
              slug={fields.slug}
              active={i === view.selected}
              root={fields.root}
              summary={fields.sessionSummary}
              pullRequests={fields.pullRequests}
              brief={fields.sessionBrief}
              todoDocuments={fields.todoDocuments}
              repos={fields.repos}
              onAddRepos={() => (view.added = fields.slug)} />
          {:else}
            <DockedDocument slug={fields.slug} id={tab.id} active={i === view.selected} />
          {/if}
        {/each}
      </div>
    </div>
  </div>

  <ContextMenu onOwnership={view.contextOwnership} />
  {#if view.switcher.visible}
    <SessionSwitcher controller={view.switcher} current={fields.slug} stickers={fields.stickers} total={fields.sessions.length} />
  {/if}

  {#if view.reviewing}
    {#key fields.slug + ":" + fields.bugReportID}
      <ReportReview slug={fields.slug} requestID={fields.bugReportID} status={fields.bugReportStatus} label={fields.bugReportLabel} onClose={view.dismissBugReport} />
    {/key}
  {/if}

  {#if fields.welcoming}
    <FirstRunOverlay />
  {:else if fields.placing}
    <PlacementOverlay />
  {:else if view.assembling}
    <Overlay
      gated={view.gated}
      settingsOpen={view.settingsOpen}
      onSettings={view.openSettings}
      onClose={() => (view.requested = false)} />
  {:else if view.picker}
    <!-- Keyed on the request it answers, so an escalation that waited out an add
         gets an overlay of its own rather than the add's spent one. -->
    {#key view.pickerKey}
      <PickerOverlay
        slug={fields.slug}
        requestID={view.pickerKey === ADD_KEY ? "" : view.pickerKey}
        escalating={view.pickerKey !== ADD_KEY}
        onClose={() => (view.added = "")} />
    {/key}
  {/if}

  <!-- Stacked rather than branched: unmounting the assembly overlay ends its draft. -->
  {#if view.settingsOpen}
    <SettingsOverlay tab={view.settingsTab} onClose={() => (view.settingsOpen = false)} />
  {/if}

  {#if present.active}
    <PresentOverlay />
  {/if}

  {#if lost}
    <LostLink />
  {/if}
  {#if machines.open}
    <ConnectDialog />
  {/if}
</div>

<style>
  .session {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--surface-app);
    overflow: hidden;
  }

  /* macOS draws its real traffic lights over the left of this band, so that
     strip is theirs and the rest of it drags the window. */
  .titlebar {
    height: var(--h-titlebar);
    flex: none;
    position: relative;
    display: flex;
    align-items: center;
    padding: 0 calc(14px * var(--ui-scale)) 0 var(--w-traffic-lights);
    background: var(--surface-chrome);
    border-bottom: 1px solid var(--border-subtle);
    user-select: none;
    --wails-draggable: drag;
    /* Above the panes, so the menu the session name opens is not painted over by
       a pane header or a tab strip, each of which stacks itself above the pane. */
    z-index: 6;
  }

  .titlebar.raised {
    z-index: 36;
  }

  /* Centred on the window rather than on the room the lights and the tools
     leave, so the name does not shift when either changes width. Capped at 60%
     of it, so a long name truncates instead of pushing the group off centre. */
  .identity {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: calc(10px * var(--ui-scale));
    max-width: 60%;
    min-width: 0;
    --wails-draggable: no-drag;
  }

  .anchored {
    position: relative;
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .name {
    display: flex;
    align-items: center;
    gap: calc(8px * var(--ui-scale));
    min-width: 0;
    max-width: calc(460px * var(--ui-scale));
    padding: calc(4px * var(--ui-scale)) calc(8px * var(--ui-scale));
    background: transparent;
    border: 1px solid transparent;
    cursor: pointer;
  }

  .name:hover {
    border-color: var(--border-subtle);
  }

  .said {
    font: var(--display-xs);
    letter-spacing: -0.01em;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .agent-label {
    display: inline-flex;
    align-items: center;
    gap: calc(6px * var(--ui-scale));
  }

  .caret {
    flex: none;
    color: var(--text-muted);
  }

  .tools {
    margin-left: auto;
    display: flex;
    gap: calc(8px * var(--ui-scale));
    --wails-draggable: no-drag;
  }

  .panels {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .work {
    display: contents;
  }

  .work.hidden {
    display: none;
  }

  /* Bordered on both sides, so the pane header terminates against the rail and
     the docked pane instead of bleeding into them. */
  .agent {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    border-left: 1px solid var(--border-subtle);
    border-right: 1px solid var(--border-subtle);
  }

  /* An undragged right pane gives way before the conversation drops below one rail width. */
  .agent.kept {
    min-width: var(--w-rail);
  }

  .assistant-mode {
    font: var(--machine-sm);
    font-size: calc(11px * var(--ui-scale));
    color: var(--text-primary);
  }

  .report-action {
    flex: none;
    display: flex;
    justify-content: flex-end;
    padding: calc(6px * var(--ui-scale)) calc(8px * var(--ui-scale));
    background: var(--surface-chrome);
    border-bottom: 1px solid var(--border-subtle);
  }

  /* A zero-size point for the menu to resolve its own position against. */
  .human {
    width: var(--w-human-pane);
    flex: 0 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface-terminal);
  }

  .human.dragged {
    flex: none;
  }
</style>
