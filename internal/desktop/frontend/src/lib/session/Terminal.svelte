<script>
  import { onDestroy, onMount } from "svelte";
  import TerminalPane from "../shell/TerminalPane.svelte";
  import { latestPerFrame } from "../frame.js";
  import { onScale } from "../scale.svelte.js";
  import { createTerminalActivation } from "../terminal-focus.js";
  import { Events } from "../wails.js";
  import { TERMINAL_CONTROL_EVENT } from "../bridge/generated.js";
  import { ackPTY, replyPTY, resizePTY, startPTY, takePTY, writePTY } from "./calls.js";
  import { createTerminalPainter, encode, fontsReady, inputSender, mount, watchSize } from "../xterm.js";

  /** @type {{id: string, pty: import("./services.js").PTY, active?: boolean,
   *   focus?: number, focusPending?: boolean, focusEligible?: boolean, onFocused?: (generation: number) => void}} */
  let { id, pty, active = false, focus = 0, focusPending = false, focusEligible = true, onFocused } = $props();

  let host;
  let term = $state();
  let teardown;
  let fit;
  let renderer;
  let live = true;
  /** Unknown until the workbench says. @type {boolean | undefined} */
  let held;

  const activation = createTerminalActivation({
    frame: requestAnimationFrame,
    cancelFrame: cancelAnimationFrame,
    refit: () => fit?.(),
    redraw: () => term?.refresh(0, term.rows - 1),
    focus: () => term?.focus(),
    handled: (generation) => onFocused?.(generation),
  });

  // Activation acknowledges a focus request as delivered, so it must not run
  // before there is a terminal to deliver one to.
  $effect(() => {
    if (term) activation.update(active, focus, focusPending, focusEligible);
  });

  $effect(() => {
    if (!term) return;
    if (active) renderer.show();
    else renderer.hide();
  });

  // An async onMount callback returns a Promise, not a cleanup Svelte would
  // call, so teardown is set here and onDestroy reads it instead.
  onMount(() => {
    (async () => {
      await fontsReady();
      if (!live) return;
      const sender = inputSender({
        write: (data) => writePTY(pty, id, data),
        reply: (data) => replyPTY(pty, id, data),
        take: () => takePTY(pty, id),
      });
      const input = { ...sender, held: () => held !== false };
      const started = mount(host, { input, background: "--surface-terminal", terminal: id, pane: pty.pane });
      const { refit, dispose, show, hide } = started;
      renderer = { show, hide };
      term = started.term;
      const painter = createTerminalPainter(term, (lifetime, offset) => ackPTY(pty, id, lifetime, offset));
      fit = () => refit((cols, rows) => resizePTY(pty, id, cols, rows));

      const control = (told) => {
        const took = held === false && told.held;
        const watched = held !== true;
        held = told.held;
        if (held && watched) {
          started.watch(undefined);
          fit();
        }
        // A daemon that names no size leaves this window at its own.
        if (!held && told.cols > 0) started.watch({ cols: told.cols, rows: told.rows });
        if (took) started.focused();
      };
      const offControl = Events.On(TERMINAL_CONTROL_EVENT + id, (event) => painter.after(() => control(event.data)));
      const offData = Events.On(pty.data + id, (event) => painter.paint(event.data));
      const dim = (line) => painter.paint({ encoded: encode("\r\n\x1b[2m[" + line + "]\x1b[0m\r\n") });
      const offExit = Events.On(pty.exit + id, (event) => painter.complete(event.data));
      const stopWatch = watchSize(host, fit);
      // xterm re-measures its cell after the option changes, so a fit in the same frame reads the old cell.
      const refitScaled = latestPerFrame(() => fit());
      const offScale = onScale((percent) => {
        started.scale(percent);
        refitScaled.schedule();
      });

      teardown = () => {
        offScale();
        refitScaled.cancel();
        offControl();
        offData();
        offExit();
        stopWatch();
        painter.dispose();
        dispose();
      };

      const spawned = await startPTY(pty, id, term.cols, term.rows);
      if (!spawned.ok && live) dim("could not start: " + (spawned.error?.message ?? spawned.error));
    })();
  });

  onDestroy(() => {
    live = false;
    activation.destroy();
    teardown?.();
  });
</script>

<!-- Hidden rather than unmounted: a surface you switch away from keeps running,
     and tearing down its terminal would lose the scrollback with it. -->
<TerminalPane style="display: {active ? 'flex' : 'none'}">
  <div class="host" data-terminal-id={id} bind:this={host}></div>
</TerminalPane>

<style>
  .host {
    flex: 1;
    min-height: 0;
  }

  .host:global([data-overflowing]) {
    overflow: auto;
  }
</style>
