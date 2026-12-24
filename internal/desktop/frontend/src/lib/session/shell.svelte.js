import { sessionSwitcher } from "./switcher.svelte.js";
import { macOS } from "../platform.js";
import { untrack } from "svelte";
import { escalate as escalateSession, pending as pendingAssembly } from "../assembly/calls.js";
import { assemblyGated, assemblyOpen, pickerKey, pickerOpen } from "../assembly/steps.js";
import { ASSEMBLY_REQUESTED_EVENT, MODE_LABELS, WINDOW_KINDS } from "../bridge/generated.js";
import { chrome } from "../chrome.svelte.js";
import { findShortcut } from "../find.js";
import {
  closeWindow,
  openDocument,
  openShell,
  reorderWindow,
  selectWindow,
  surfaces,
} from "../docked.svelte.js";
import {
  humanWidth,
  readStored,
  roomFor,
  selectedTab,
  sidebarWidth,
  sidebarWidthKey,
  storedSidebarWidth,
  storedWidth,
  widthKey,
  writeStored,
} from "../layout.js";
import { machine } from "../machine/machine.svelte.js";
import { present } from "../panes/present.svelte.js";
import { relative } from "../relative.js";
import { show, showDashboard, reveal } from "../sessions.js";
import { opensSettings, opensSwitcher, position } from "../shortcuts.js";
import {
  consumeTerminalFocus,
  focusGenerationIn,
  focusPendingIn,
  focusTerminal,
} from "../terminal-focus.js";
import { copyText, Events } from "../wails.js";

export function shell() {
  const session = chrome();
  let fields = $derived(session.fields);
  let dashboard = $derived(!fields.slug);
  const open = surfaces(() => fields.slug);
  const machines = machine();

  let dragged = $state(/** @type {Record<string, number>} */ ({}));
  let sidebarDragged = $state(storedSidebarWidth(readStored));
  let panels = $state(0);
  let railMeasured = $state(0);
  let measured = $state(0);

  let width = $derived(dragged[fields.slug] ?? storedWidth(readStored, fields.slug));
  let sidebarSize = $derived(sidebarWidth(sidebarDragged));
  let rail = $derived(sidebarSize || railMeasured);
  let room = $derived(roomFor(panels, rail));
  let human = $derived(humanWidth(width, room));

  const resize = (next) => (dragged = { ...dragged, [fields.slug]: next });

  function commit(next) {
    resize(next);
    writeStored(widthKey(fields.slug), next);
  }

  function commitSidebar(next) {
    sidebarDragged = next;
    writeStored(sidebarWidthKey(), next);
  }

  /** @type {Record<string, {generation: number, pending: boolean}>} */
  let terminalFocus = $state({});
  const request = (id) => {
    if (id) terminalFocus = focusTerminal(terminalFocus, id);
  };

  let selected = $derived(selectedTab(open.tabs, open.selected));

  // Go owns the selection, so a rejected Select leaves the strip where Go last
  // put it and the keyboard where it was.
  async function select(tab) {
    if (!tab?.id) return;
    try {
      await selectWindow(fields.slug, tab.id);
    } catch {
      return;
    }
    if (tab.kind === WINDOW_KINDS.TERMINAL) request(tab.id);
  }

  // Go owns the order too, so a refused move leaves the strip as Go last drew it.
  async function reorder(from, to) {
    const tab = open.tabs[from];
    if (!tab?.id) return;
    try {
      await reorderWindow(fields.slug, tab.id, to);
    } catch {}
  }

  async function newShell() {
    try {
      await select({ id: await openShell(), kind: WINDOW_KINDS.TERMINAL });
    } catch {}
  }

  let listing = $state(false);

  // A session with no editor has nothing to open and no room here to say so.
  async function read(path) {
    listing = false;
    try {
      await openDocument(path);
    } catch {}
  }

  // The session on screen may have no rail row yet: a session is named by
  // adopting it, which happens once the window is already up.
  let conversations = $derived([
    ...(fields.terminal ? [{ terminal: fields.terminal, slug: fields.slug }] : []),
    ...fields.sessions.filter((row) => row.terminal && row.terminal !== fields.terminal),
  ]);

  let repositoryDocuments = $derived(
    fields.repositoryDocuments.map((repo) => ({
      label: repo.name,
      items: repo.documents.map((doc) => ({
        tag: doc.kind,
        id: doc.id,
        label: doc.name,
        path: doc.path,
      })),
    })),
  );

  /** @type {import("../shell/menu.js").MenuItem[]} */
  let documentMenu = $derived([
    ...fields.documents.map((doc) => ({
      tag: doc.kind,
      id: doc.id,
      label: doc.name,
      meta: relative(doc.at, "compact"),
      path: doc.path,
    })),
    ...(repositoryDocuments.length ? ["-", { heading: "In-repo" }, ...repositoryDocuments] : []),
  ]);
  let hasDocuments = $derived(fields.documents.length > 0 || repositoryDocuments.length > 0);

  // The branch was reference material sitting in the titlebar as a label. It is
  // now behind the session's name, where the things you do with it also live.
  let identityOpen = $state(false);
  /** @type {import("../shell/menu.js").MenuItem[]} */
  let identityMenu = $derived([
    ...branchItems(),
    { label: "Copy branch name", icon: "copy", act: () => copyText(fields.branch), enabled: Boolean(fields.branch) },
    { label: "Copy workspace path", icon: "copy", act: () => copyText(fields.root), disabled: !fields.root },
    ...(machines.view.host ? [] : [/** @type {const} */ ({ label: "Open workspace in Finder", icon: "worktree", act: revealWorkspace, disabled: !fields.root })]),
  ]);

  /** @returns {import("../shell/menu.js").MenuItem[]} */
  function branchItems() {
    return fields.branch ? [{ heading: "Branch" }, { label: fields.branch, icon: "branch", disabled: true }, "-"] : [];
  }

  async function revealWorkspace() {
    identityOpen = false;
    try {
      await reveal(fields.slug);
    } catch {}
  }

  function chose(item) {
    identityOpen = false;
    item?.act?.();
  }

  // The menu belongs to the session it opened on, and the dashboard unmounts it without a dismissal.
  let identityFor = "";
  $effect(() => {
    if (fields.slug === identityFor) return;
    identityFor = fields.slug;
    identityOpen = false;
  });

  let requested = $state(false);
  let escalating = $state(false);
  let settingsOpen = $state(false);
  let settingsTab = $state(/** @type {import("../settings/tabs.js").SettingsTab} */ ("general"));
  /** @param {import("../settings/tabs.js").SettingsTab} [tab] */
  const openSettings = (tab = "general") => {
    settingsTab = tab;
    settingsOpen = true;
  };
  let reviewed = $state("");
  let reviewKey = $derived(fields.slug + ":" + fields.bugReportID);
  let reviewing = $derived(Boolean(fields.bugReportID) && reviewed === reviewKey);
  $effect(() => {
    if (reviewed && reviewed !== reviewKey) reviewed = "";
  });
  // An escalation is the shown session's own pending request, so switching
  // session takes its picker with it. Add-repos is this page's, and belongs to
  // the session it was pressed on for the same reason.
  let added = $state("");
  let assembling = $derived(assemblyOpen(requested, session.settled, fields.slug, fields.sessions.length));
  let gated = $derived(assemblyGated(fields.slug, fields.sessions.length));
  let pickerFor = $derived(pickerKey(added, fields.slug, fields.pickerID));
  let picker = $derived(pickerOpen(added, fields.slug, fields.pickerID));
  let covered = $derived(
    fields.welcoming || fields.placing || assembling || picker || settingsOpen || present.active || reviewing || machines.open || Boolean(machines.view.lost),
  );

  let railBlocked = $state(false);
  let contextBlocked = $state(false);
  const clearFocus = () => { terminalFocus = {}; };
  const switcher = sessionSwitcher({ fields: () => fields,
    blocked: () => covered || railBlocked || contextBlocked || identityOpen || listing,
    covered: () => covered, show, showDashboard, clearFocus, request });
  const gate = (event) => {
    if (opensSwitcher(event, macOS)) {
      event.preventDefault();
      event.stopImmediatePropagation();
      if (!event.repeat) switcher.open();
      return;
    }
    if (switcher.ownsFocus && (position(event) || opensSettings(event, macOS) ||
        findShortcut(event))) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  };
  window.addEventListener("keydown", gate, true);
  $effect(() => () => window.removeEventListener("keydown", gate, true));

  async function escalate() {
    if (escalating || fields.mode !== MODE_LABELS.ASSISTANT) return;
    escalating = true;
    try {
      await escalateSession(fields.slug);
    } catch {}
    escalating = false;
  }

  $effect(() => {
    let live = true;
    const off = Events.On(ASSEMBLY_REQUESTED_EVENT, () => (requested = true));
    pendingAssembly()
      .then((ticket) => {
        if (live && ticket) requested = true;
      })
      .catch(() => {});
    const onKey = (event) => {
      if (!opensSettings(event, macOS)) return;
      event.preventDefault();
      if (!fields.welcoming && !machines.view.lost) openSettings();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      live = false;
      off();
      window.removeEventListener("keydown", onKey);
    };
  });

  // Arriving at a session is a surface the user asked for, so its conversation
  // takes the keyboard; every other chrome payload leaves it alone.
  let shown = "";
  $effect(() => {
    const id = fields.terminal;
    if (id === shown) return;
    shown = id;
    untrack(() => { if (!switcher.ownsFocus) request(id); });
  });

  // An overlay covering the terminal hands the keyboard back when it goes, the
  // same way the rail's menu and its confirm do. Watching the state rather than
  // the dismissal catches the picker the backend closes, which no handler here
  // ever sees.
  let wasCovered = false;
  $effect(() => {
    const back = wasCovered && !covered;
    wasCovered = covered;
    if (back) untrack(() => { if (!switcher.ownsFocus) request(fields.terminal); });
  });

  return {
    switcher,
    get dashboard() { return dashboard; },
    get focusEligible() { return !covered && !switcher.ownsFocus; },
    railOwnership: (value) => { railBlocked = value; },
    contextOwnership: (value) => { contextBlocked = value; },
    get reviewing() { return reviewing; },
    reviewBugReport: () => { reviewed = reviewKey; },
    dismissBugReport: () => { reviewed = ""; },
    get fields() {
      return fields;
    },
    get panels() {
      return panels;
    },
    set panels(value) {
      panels = value;
    },
    get railMeasured() {
      return railMeasured;
    },
    set railMeasured(value) {
      railMeasured = value;
    },
    get measured() {
      return measured;
    },
    set measured(value) {
      measured = value;
    },
    get sidebarSize() {
      return sidebarSize;
    },
    get rail() {
      return rail;
    },
    get room() {
      return room;
    },
    get human() {
      return human;
    },
    resize,
    commit,
    reset: () => commit(0),
    resizeSidebar: (next) => (sidebarDragged = next),
    commitSidebar,
    resetSidebar: () => commitSidebar(0),

    get tabs() {
      return open.tabs;
    },
    get selected() {
      return selected;
    },
    select,
    reorder,
    close: (tab) => tab && closeWindow(tab.id),
    newShell,

    get conversations() {
      return conversations;
    },
    focusOf: (id) => focusGenerationIn(terminalFocus, id),
    focusPendingOf: (id) => focusPendingIn(terminalFocus, id),
    focused: (id, generation) =>
      (terminalFocus = consumeTerminalFocus(terminalFocus, id, generation)),
    handBack: () => request(fields.terminal),

    get identityOpen() {
      return identityOpen;
    },
    set identityOpen(value) {
      identityOpen = value;
    },
    get identityMenu() {
      return identityMenu;
    },
    chose,
    get documentMenu() {
      return documentMenu;
    },
    get hasDocuments() {
      return hasDocuments;
    },
    get listing() {
      return listing;
    },
    set listing(value) {
      listing = value;
    },
    read,

    get escalating() {
      return escalating;
    },
    escalate,

    get assembling() {
      return assembling;
    },
    get gated() {
      return gated;
    },
    get picker() {
      return picker;
    },
    get pickerKey() {
      return pickerFor;
    },
    get settingsOpen() {
      return settingsOpen;
    },
    set settingsOpen(value) {
      settingsOpen = value;
    },
    get settingsTab() {
      return settingsTab;
    },
    openSettings,
    get requested() {
      return requested;
    },
    set requested(value) {
      requested = value;
    },
    get added() {
      return added;
    },
    set added(value) {
      added = value;
    },
  };
}
