<script>
  import Button from "../core/Button.svelte";
  import { machine, THIS_COMPUTER } from "./machine.svelte.js";

  const machines = machine();
</script>

<Button
  variant={machines.view.host ? "outline" : "ghost"}
  size="sm"
  title="Connect to another machine"
  onclick={machines.show}>{machines.view.host || THIS_COMPUTER}</Button>
