<script>
  import { artifactTone } from "../artifacts.js";
  import { ARTIFACT_KINDS } from "../bridge/generated.js";
  import Button from "../core/Button.svelte";
  import CapsLabel from "../core/CapsLabel.svelte";
  import Chip from "../core/Chip.svelte";
  import { tick, untrack } from "svelte";
  import { copyText } from "../wails.js";
  import ArtifactPane from "./ArtifactPane.svelte";
  import QuestionCard from "./QuestionCard.svelte";
  import ReaderPips from "./ReaderPips.svelte";
  import { diagrams, links, viewport } from "./actions.js";
  import { clampedSpan, partition, reach, screenFor } from "./deck.js";
  import { deck } from "./deck.svelte.js";
  import MarkdownPane from "./MarkdownPane.svelte";
  import { render } from "./markdown.js";
  import { reader, scrolls } from "./reader.svelte.js";
  import { answerable } from "./answerable.svelte.js";
  import { sendSpecAnswers } from "./spec-calls.js";
  import { draftKey, parseSpec, reapply, spliceAnswer } from "./spec.js";
  import "./deck.css";
  import "./markdown.css";

  /** @type {{doc: {text: string, hash?: string, format: string, source: string, path?: string, kind?: string, line?: number, to?: number, viewportEpoch?: number}, id: string, active?: boolean, scrollRoot?: HTMLElement, onScroller?: (element: HTMLElement | null) => void}} */
  let { doc, id, active = false, scrollRoot, onScroller } = $props();

  const answers = answerable({
    id: () => id,
    doc: () => doc,
    splice,
    reloaded: "The spec changed on disk, so it reloaded. Your answer is kept here: pick again or press ⌘↵ to save it.",
  });
  const { pending, saves } = answers;

  /** @param {string} text @param {string} key @param {{id: string, heading: string, letter: string, note: string}} draft
   * @returns {string | null} */
  function splice(text, key, draft) {
    const question = spec.open.find((open) => draftKey(open) === key);
    return question ? spliceAnswer(text, question, draft) : null;
  }
  let source = $derived(answers.source);
  let epoch = $derived(answers.epoch);
  let shown = $derived({ ...doc, text: source.text, viewportEpoch: epoch });

  let rendered = $derived(render(source.text));
  let spec = $derived(parseSpec(source.text));
  let laid = $derived(reapply(spec, pending));
  let heading = $derived(rendered.title || (doc.source ? doc.source.split("/").pop() : ""));

  let slides = $derived(slidesOf(spec));
  // Ranges no screen shows still have to claim their blocks, or they would land in the overview.
  let parts = $derived(partition(rendered.body, [...slides, ...unshown(spec)]));

  let drafts = $derived(laid.questions.map(({ question, draft }) => draft ?? draftOf(question)));
  let answered = $derived(drafts.filter((draft) => draft.letter || draft.note.trim()).length);
  let nextOpen = $derived(drafts.findIndex((draft) => !draft.letter && !draft.note.trim()));

  /** @param {ReturnType<typeof parseSpec>} parsed */
  function slidesOf(parsed) {
    const questions =
      (parsed.open.length > 0 || laid.detached.length > 0) && parsed.openSection
        ? [{ kind: "questions", name: "Open questions", ...parsed.openSection }]
        : [];
    const decisions = parsed.decisions.map((decision) => ({
      kind: decision.kind,
      name: decision.id ? `${decision.id} — ${decision.label}` : decision.label,
      from: decision.from,
      to: decision.to,
    }));
    const others = parsed.sections.map((section) => ({ kind: "section", ...section }));
    return [...questions, ...decisions, ...others].sort((a, b) => a.from - b.from);
  }

  /** @param {ReturnType<typeof parseSpec>} parsed */
  function unshown(parsed) {
    const hidden = [];
    if (parsed.open.length === 0 && laid.detached.length === 0 && parsed.openSection)
      hidden.push(parsed.openSection);
    if (parsed.decisionsSection) {
      const first = parsed.decisions[0];
      hidden.push({
        from: parsed.decisionsSection.from,
        to: first ? first.from - 1 : parsed.decisionsSection.to,
      });
    }
    return hidden;
  }

  /** @param {number} index */
  function rowState(index) {
    const saved = saves.get(draftKey(spec.open[index]))?.state;
    if (saved === "failed" || saved === "reloaded") return "Not saved";
    if (saved === "unsaved" || saved === "saving") return "Saving…";
    const draft = drafts[index];
    if (draft.letter) return `Answered ${draft.letter}`;
    return draft.note.trim() ? "Own answer" : "Open";
  }

  /** @param {import("./spec.js").Question} question */
  function draftOf(question) {
    return { letter: question.answer?.letter ?? "", note: question.answer?.note ?? "" };
  }

  /** @type {HTMLElement | undefined} */
  let sheet = $state();
  /** @type {HTMLElement | undefined} */
  let reading = $state();
  let focus = $state(0);

  const at = deck({
    slides: () => slides,
    line: () => doc.line ?? 0,
    followed: () => 0,
    live: () => false,
    body: () => sheet,
  });

  const view = reader({
    structured: "spec",
    doc: () => doc,
    reload: () => at.reload(),
  });

  $effect(() => {
    at.clamp(slides.length);
  });

  $effect(() => {
    if (focus >= spec.open.length) focus = Math.max(0, spec.open.length - 1);
  });

  scrolls({
    reading: () => view.reading,
    structured: () => sheet,
    document: () => reading,
    when: () => slides.length > 0,
    onScroller: () => onScroller,
  });

  let scrolled = $state(0);
  let viewing = $derived(view.reading ? scrolled : at.current);
  let onQuestions = $derived(!view.reading && slides[at.current - 1]?.kind === "questions");
  let pips = $derived([
    { label: "Overview", summary: true },
    ...slides.map((slide) => ({
      label: slide.name,
      summary: slide.kind === "section",
      color:
        slide.kind === "questions"
          ? answered === spec.open.length
            ? "var(--state-success)"
            : "var(--state-waiting)"
          : slide.kind === "section"
            ? undefined
            : artifactTone(ARTIFACT_KINDS.SPEC),
    })),
  ]);
  let counter = $derived(viewing === 0 ? "Overview" : (slides[viewing - 1]?.name ?? ""));

  /** @param {{intervals: {line: number, to: number}[]}} state */
  function spy(state) {
    if (state.intervals.length === 0) return;
    const ended =
      scrollRoot && scrollRoot.scrollTop + scrollRoot.clientHeight >= scrollRoot.scrollHeight - 2;
    const line = ended ? state.intervals[state.intervals.length - 1].to : state.intervals[0].line;
    scrolled = screenFor(slides, line);
  }

  /** @param {number} screen */
  const jump = (screen) =>
    reach(screen, {
      reading: view.reading,
      root: reading,
      show: at.show,
      starts: [spec.preamble.from, ...slides.map((slide) => slide.from)],
    });

  /** @param {number} index */
  async function focusCard(index) {
    focus = Math.max(0, Math.min(index, spec.open.length - 1));
    await tick();
    sheet
      ?.querySelector(`[data-question="${spec.open[focus]?.id}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }

  function showQuestions(index) {
    const screen = slides.findIndex((slide) => slide.kind === "questions") + 1;
    if (screen > 0) at.show(screen);
    focusCard(index);
  }

  /** @param {number} index @param {Partial<{letter: string, note: string}>} change */
  function edit(index, change, typed = false) {
    const question = spec.open[index];
    if (!question) return "";
    const key = draftKey(question);
    sent = null;
    const draft = { id: question.id, heading: question.heading, ...drafts[index], ...change };
    if (typed) answers.type(key, draft);
    else answers.put(key, draft);
    return key;
  }

  /** @param {number} index @param {string} letter */
  function pick(index, letter) {
    commit(edit(index, { letter: drafts[index]?.letter === letter ? "" : letter }));
  }

  /** @param {number} index @param {string} note */
  function note(index, note) {
    edit(index, { note }, true);
  }

  const commit = answers.commit;

  let blocked = $derived.by(() => {
    const waiting = answers.waiting;
    if (waiting === "saving") return "Wait for the save to finish.";
    if (waiting === "failed") return "An answer did not save. Save it again first.";
    if (laid.detached.length > 0) return "Copy or discard the detached answers first.";
    if (waiting === "typed") return "Save your typed answer first: click outside the field or press ⌘↵.";
    if (answered === 0) return "Answer at least one question first.";
    return "";
  });
  let sent = $state(/** @type {{ok: boolean, message: string} | null} */ (null));

  async function send() {
    if (blocked) return;
    const typed = await sendSpecAnswers(id);
    sent = typed.ok
      ? { ok: true, message: "Typed into the conversation." }
      : { ok: false, message: `Could not type into the conversation: ${typed.error?.message ?? typed.error}` };
  }

  /** @param {{id: string, heading: string}} draft */
  function discard(draft) {
    answers.discard(draftKey(draft));
  }

  /** @param {KeyboardEvent} event */
  function onKey(event) {
    if (!active || slides.length === 0) return;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const from = /** @type {HTMLElement} */ (event.target);
    const field = /^(input|textarea|select)$/i.test(from?.tagName ?? "");
    if (from?.isContentEditable || field) return;
    const key = event.key;
    if (key === "ArrowRight") at.show(at.current + 1);
    else if (key === "ArrowLeft") at.show(at.current - 1);
    else if (onQuestions && (key === "ArrowDown" || key === "j")) focusCard(focus + 1);
    else if (onQuestions && (key === "ArrowUp" || key === "k")) focusCard(focus - 1);
    else if (onQuestions && /^[a-z]$/i.test(key) && spec.open[focus]?.options.some((option) => option.letter === key.toUpperCase()))
      pick(focus, key.toUpperCase());
    else return;
    event.preventDefault();
  }

  const port = viewport({
    span: () => clampedSpan(doc, at.current > 0 ? slides[at.current - 1] : spec.preamble),
    epoch: () => epoch,
    marking: () => !untrack(() => at.retired),
  });
</script>

<svelte:window onkeydown={onKey} />

{#if !spec.isSpec}
  <MarkdownPane doc={shown} {id} {active} {scrollRoot} />
{:else}
  <ArtifactPane
    {doc}
    pips
    structured="spec"
    label="Spec"
    mode={view.mode}
    onMode={(next) => (view.mode = next)}>
    {#snippet tag()}
      <Chip>{doc.kind ?? ARTIFACT_KINDS.SPEC}</Chip>
    {/snippet}
    {#snippet body()}
      {#if view.reading}
        <div class="reading artifact-deck" bind:this={reading}>
          <h1 class="display-lg">{spec.title || heading}</h1>
          <MarkdownPane doc={shown} {id} {active} {scrollRoot} bare onMeasure={spy} />
        </div>
      {:else}
        <div
          class="deck artifact-deck"
          bind:this={sheet}
          data-document-source={doc.source}
          use:links={doc.source}
          use:diagrams={{ id, text: source.text }}
          use:port={{ id, active, scrollRoot, key: at.current, request: epoch }}>
          <section class="screen hero" data-screen="overview" hidden={viewing !== 0}>
            <CapsLabel>Spec · {spec.decisionCount} {spec.decisionCount === 1 ? "decision" : "decisions"}</CapsLabel>
            <h1 class="display-lg">{spec.title || heading}</h1>
            <div class="markdown lead">{@html parts.preamble}</div>
            <div class="tally" data-tally>
              {#if spec.open.length === 0}
                <span class="says">No open questions</span>
              {:else}
                <span class="says">{answered} of {spec.open.length} answered</span>
                {#if nextOpen >= 0}
                  <Button variant="outline" size="sm" iconEnd="forward" onclick={() => showQuestions(nextOpen)}>
                    Next open question
                  </Button>
                {:else}
                  <Button variant="outline" size="sm" iconEnd="forward" onclick={() => showQuestions(0)}>Review answers</Button>
                {/if}
              {/if}
            </div>
            {#if spec.sections.length > 0}
              <CapsLabel data-list>Sections</CapsLabel>
              <ol class="rows titled" data-section-list>
                {#each spec.sections as section (section.from)}
                  <li>
                    <button
                      type="button"
                      class="row"
                      onclick={() => at.show(slides.findIndex((slide) => slide.from === section.from) + 1)}>
                      <span class="name">{section.name}</span>
                    </button>
                  </li>
                {/each}
              </ol>
            {/if}
            {#if spec.open.length > 0}
              <CapsLabel data-list>Open questions</CapsLabel>
              <ol class="rows asks" data-open-list>
                {#each spec.open as question, index (draftKey(question))}
                  <li>
                    <button
                      type="button"
                      class="row"
                      class:settled={drafts[index].letter || drafts[index].note.trim()}
                      data-ask={question.id}
                      onclick={() => showQuestions(index)}>
                      <span class="index">{question.id}</span>
                      <span class="name">{question.heading}</span>
                      <span class="ask-state" data-state={saves.get(draftKey(question))?.state}>{rowState(index)}</span>
                    </button>
                  </li>
                {/each}
              </ol>
            {/if}
            {#if spec.decisions.length > 0}
              {@const titled = spec.open.length > 0 || spec.sections.length > 0}
              {#if titled}
                <CapsLabel data-list>Decisions</CapsLabel>
              {/if}
              <ol class="rows" class:titled data-decision-list>
                {#each spec.decisions as decision, index}
                  <li>
                    <button
                      type="button"
                      class="row"
                      onclick={() => at.show(slides.findIndex((slide) => slide.from === decision.from) + 1)}>
                      <span class="index">{decision.id || index + 1}</span>
                      {#if decision.kind === "question"}<span class="decided">decided</span>{/if}
                      <span class="text">
                        <span class="name">{decision.label}{decision.kind === "group" && decision.count > 0 ? ` · ${decision.count} ${decision.count === 1 ? "decision" : "decisions"}` : ""}</span>
                        {#each decision.leads as lead}
                          <span class="lead-line">{lead}</span>
                        {/each}
                      </span>
                    </button>
                  </li>
                {/each}
              </ol>
            {/if}
          </section>
          {#each slides as slide, index}
            <section class="screen" data-screen={slide.kind === "questions" ? "questions" : slide.name} hidden={viewing !== index + 1}>
              {#if slide.kind === "questions"}
                <div class="crumb">
                  <CapsLabel>Design questions</CapsLabel>
                  <span class="count">{answered} of {spec.open.length} answered</span>
                </div>
                <h1 class="display-md">Open questions</h1>
                <div class="cards">
                  {#each spec.open as question, at (draftKey(question))}
                    <QuestionCard
                      {question}
                      draft={drafts[at]}
                      focused={focus === at}
                      state={saves.get(draftKey(question))?.state}
                      message={saves.get(draftKey(question))?.message}
                      onFocus={() => (focus = at)}
                      onPick={(letter) => pick(at, letter)}
                      onNote={(text) => note(at, text)}
                      onCommit={(explicit) => commit(draftKey(question), explicit)} />
                  {/each}
                </div>
                {#if laid.detached.length > 0}
                  <div class="detached" data-detached>
                    <CapsLabel>Detached answers</CapsLabel>
                    <p class="hint">These questions were renamed or removed while you were answering. Your text is kept here.</p>
                    {#each laid.detached as draft (draftKey(draft))}
                      <div class="orphan" data-orphan={draft.id}>
                        <span class="was">{draft.id} — {draft.heading}</span>
                        <p class="kept">{[draft.letter, draft.note].filter(Boolean).join(" — ")}</p>
                        <div class="actions">
                          <Button variant="outline" size="sm" onclick={() => copyText([draft.letter, draft.note].filter(Boolean).join("\n\n"))}>Copy</Button>
                          <Button variant="ghost" size="sm" onclick={() => discard(draft)}>Discard</Button>
                        </div>
                      </div>
                    {/each}
                  </div>
                {/if}
              {:else}
                {#if slide.kind !== "section"}
                  <div class="crumb">
                    <CapsLabel>{slide.kind === "question" ? "Resolved question" : "Decisions"}</CapsLabel>
                  </div>
                {/if}
                <h1 class="display-md">{slide.name}</h1>
                <div class="markdown" class:lifted={slide.kind !== "decision"}>{@html parts.sections[index].opening}</div>
                <div class="markdown">{@html parts.sections[index].body}</div>
              {/if}
            </section>
          {/each}
        </div>
      {/if}
    {/snippet}
    {#snippet bar()}
      {#if spec.open.length > 0}
        <div class="send">
          <span class="send-button" title={blocked || null}>
            <Button
              variant={answered === spec.open.length && !blocked ? "primary" : "outline"}
              size="sm"
              disabled={Boolean(blocked)}
              data-send
              onclick={send}>Type 'answers are in' into the conversation</Button>
          </span>
          <span class="why" class:failed={sent && !sent.ok} role="status">{blocked || sent?.message || ""}</span>
        </div>
      {/if}
    {/snippet}
    {#snippet controls()}
      <ReaderPips entries={pips} current={viewing} onSelect={jump} />
    {/snippet}
    {#snippet counter()}
      <span class="counter" title={counter}>{counter}</span>
      {#if !view.reading}
        <div class="steps">
          <Button
            variant="ghost"
            size="sm"
            aria-label="Previous screen"
            disabled={at.current === 0}
            icon="back"
            onclick={() => at.show(at.current - 1)} />
          <Button
            variant="ghost"
            size="sm"
            aria-label="Next screen"
            disabled={at.current === slides.length}
            icon="forward"
            onclick={() => at.show(at.current + 1)} />
        </div>
      {/if}
    {/snippet}
  </ArtifactPane>
{/if}

<style>
  .tally {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: calc(14px * var(--ui-scale));
    margin-top: calc(26px * var(--ui-scale));
    padding-left: var(--gutter);
  }

  .tally .says {
    font: var(--machine-bold);
    font-size: calc(14px * var(--ui-scale));
    color: var(--text-primary);
  }

  .screen > :global(.caps),
  .crumb {
    padding-left: var(--gutter);
  }

  .crumb {
    display: flex;
    align-items: center;
    gap: calc(12px * var(--ui-scale));
    padding-top: calc(18px * var(--ui-scale));
  }

  .count {
    font: var(--machine-sm);
    color: var(--text-muted);
  }

  .cards {
    display: flex;
    flex-direction: column;
    gap: calc(22px * var(--ui-scale));
    padding-left: var(--gutter);
  }

  .hero > :global(.caps[data-list]) {
    display: block;
    margin-top: calc(26px * var(--ui-scale));
  }

  .rows.titled,
  .rows.asks {
    margin-top: calc(8px * var(--ui-scale));
  }

  .row .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: calc(4px * var(--ui-scale));
    min-width: 0;
  }

  .row .decided,
  .row .ask-state {
    font: var(--machine-sm);
    color: var(--text-muted);
  }

  .row .ask-state {
    flex: none;
    font: var(--machine-bold);
    color: var(--state-waiting);
  }

  .row.settled .ask-state {
    font: var(--machine-sm);
    color: var(--state-success);
  }

  .row.settled .name {
    color: var(--text-muted);
  }

  .row .ask-state[data-state="failed"],
  .row .ask-state[data-state="reloaded"] {
    color: var(--state-failed);
  }

  .row .lead-line {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .asks .row > .name {
    flex: 1;
    min-width: 0;
  }

  .row .lead-line {
    font: var(--machine-sm);
    color: var(--text-muted);
  }

  /* The pane names the section already; the heading stays measurable for the viewport. */
  .lifted {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: 0;
    padding: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .send {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: calc(12px * var(--ui-scale));
    padding: calc(8px * var(--ui-scale)) var(--pane-pad);
    border-bottom: var(--border-width) solid var(--border-subtle);
  }

  .why {
    min-width: 0;
    font: var(--machine-sm);
    color: var(--text-muted);
  }

  .why.failed {
    color: var(--state-failed);
  }

  .detached {
    display: flex;
    flex-direction: column;
    gap: calc(12px * var(--ui-scale));
    margin-top: calc(26px * var(--ui-scale));
    padding-left: var(--gutter);
  }

  .hint,
  .kept {
    margin: 0;
    font: var(--machine-sm);
    color: var(--text-secondary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .orphan {
    display: flex;
    flex-direction: column;
    gap: calc(8px * var(--ui-scale));
    padding: calc(12px * var(--ui-scale)) calc(14px * var(--ui-scale));
    border: var(--border-width) dashed var(--state-waiting);
  }

  .was {
    font: var(--machine-bold);
    color: var(--text-primary);
  }

  .actions {
    display: flex;
    gap: calc(8px * var(--ui-scale));
  }

  :global(html[data-narrow]) .detached {
    padding-left: 0;
  }

  :global(html[data-narrow]) .cards,
  :global(html[data-narrow]) .tally {
    padding-left: 0;
  }
</style>
