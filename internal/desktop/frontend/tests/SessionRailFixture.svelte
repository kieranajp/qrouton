<script>
  import { onMount } from "svelte";
  import Rail from "../src/lib/session/Rail.svelte";
  import { CHROME_EVENT } from "../src/lib/bridge/generated.js";
  import { labelled } from "./session-rail-stickers.js";
  import { Events } from "../src/lib/wails.js";

  const first = {
    name: "Checkout migration",
    slug: "checkout",
    terminal: "conversation-checkout",
    initials: "CM",
    repos: [
      { name: "acme/web", role: "editing" },
      { name: "acme/a-very-long-editing-repository-name", role: "editing" },
    ],
    summary: { attention: "unread", active: 2, coverage: "full", running: true },
    docs: 3,
    opened: new Date(Date.now() - 120000).toISOString(),
    sticker: "",
    runner: "claude",
    profile: "work",
  };
  let sessions = $state([
    first,
    ...Array.from({ length: 11 }, (_, index) => ({
      name: `Session ${index + 2}`,
      slug: `session-${index + 2}`,
      initials: `S${index + 2}`,
      repos: [],
      summary: { attention: "none", active: 0, coverage: "none", running: false },
      docs: 0,
      todos: index === 0 ? { open: 7 } : undefined,
      opened: new Date(Date.now() - (index + 1) * 86400000).toISOString(),
      sticker: "",
      runner: index === 0 ? "codex" : "claude",
      profile: "",
    })),
  ]);
  let profiles = $state([
    { runner: "claude", profiles: [{ id: "work", label: "Work" }, { id: "home", label: "Home" }] },
  ]);
  let selected = $state("checkout");
  /** @type {HTMLButtonElement | undefined} */
  let focusProbe;
  let stickers = $state(labelled({}));

  onMount(() =>
    Events.On(CHROME_EVENT, (event) => {
      stickers = event.data.stickers;
    }),
  );

  function stateless() {
    sessions = sessions.map((session) =>
      session.slug === "checkout"
        ? { ...session, summary: { attention: "unknown", active: 2, coverage: "full", running: true } }
        : session,
    );
  }

  function headline(summary) {
    sessions = sessions.map((session) =>
      session.slug === "checkout" ? { ...session, summary: { coverage: "full", running: true, ...summary } } : session,
    );
  }

  function counts(docs, open) {
    sessions = sessions.map((session) => (session.slug === "checkout" ? { ...session, docs, todos: { open } } : session));
  }

  function load(slug) {
    sessions = sessions.map((session) =>
      session.slug === slug
        ? { ...session, terminal: `conversation-${slug}`, summary: { ...session.summary, running: true } }
        : session,
    );
  }

  /** @type {Rail | undefined} */
  let rail = $state();

  window.sessionRail = {
    openElsewhere: (slug) => rail?.openSession(slug),
    setProfiles: (groups) => (profiles = groups),
    stateless,
    headline,
    counts,
    shown: (slug) => {
      selected = slug;
      load(slug);
    },
    load,
    order: () => sessions.map((row) => row.slug),
    remove: (slug) => (sessions = sessions.filter((row) => row.slug !== slug)),
    reordered: (slug, targetSlug) => {
      const source = sessions.findIndex((row) => row.slug === slug);
      const target = sessions.findIndex((row) => row.slug === targetSlug);
      if (source < 0 || target < 0) return;
      const next = [...sessions];
      const [row] = next.splice(source, 1);
      next.splice(target, 0, row);
      sessions = next;
    },
    unloaded: (slug) => {
      sessions = sessions.map((session) =>
        session.slug === slug
          ? {
              ...session,
              terminal: "",
              summary: { attention: "none", active: 0, coverage: "none", running: false },
            }
          : session,
      );
      if (selected === slug) selected = "";
    },
    rename: (slug, name) => {
      sessions = sessions.map((session) => (session.slug === slug ? { ...session, name } : session));
    },
    stickerChanged: (slug, sticker) => {
      sessions = sessions.map((session) =>
        session.slug === slug ? { ...session, sticker } : session,
      );
    },
    setStickerLabels: (labels) =>
      (stickers = stickers.map((item) => ({ ...item, label: labels[item.id] ?? item.label }))),
  };
</script>

<button class="focus-probe" aria-label="Conversation focus" bind:this={focusProbe}>Conversation focus</button>
<div class="frame">
  <Rail
    bind:this={rail}
    {sessions}
    slug={selected}
    {stickers}
    {profiles}
    onNewSession={() => {}}
    onDismissed={() => focusProbe?.focus()} />
  <div class="editor-probes">
    <input aria-label="Input drop probe" value="Input unchanged" />
    <textarea aria-label="Textarea drop probe">Textarea unchanged</textarea>
    <div contenteditable="true" role="textbox" aria-label="Editable drop probe">Editable unchanged</div>
  </div>
</div>

<style>
  .frame {
    height: 100%;
    display: flex;
  }

  .editor-probes {
    margin: 80px;
    display: flex;
    flex-direction: column;
    gap: 20px;
    width: 240px;
  }

  .focus-probe {
    position: fixed;
    left: -10000px;
  }
</style>
