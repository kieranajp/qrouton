<script>
  import { onMount } from "svelte";
  import Button from "../core/Button.svelte";
  import TextField from "../forms/TextField.svelte";
  import { answerQuestion } from "./calls.js";
  import { machine } from "./machine.svelte.js";

  const machines = machine();
  let question = $derived(machines.view.question);
  let trusting = $derived(question.includes("(yes/no"));
  let answer = $state("");
  /** @type {HTMLElement} */
  let asked;

  // Trust never has the keyboard first, so a stray Enter cannot give it.
  onMount(() => (asked.querySelector("input") ?? asked).focus());

  function send() {
    answerQuestion(trusting ? "yes" : answer);
    answer = "";
  }

  const key = (event) => {
    if (event.key !== "Enter") return;
    event.stopPropagation();
    send();
  };
</script>

<div class="asked" role="group" aria-label="ssh asks" tabindex="-1" bind:this={asked}>
  <p>{question}</p>
  {#if !trusting}<TextField type="password" aria-label="Answer" autocomplete="off" bind:value={answer} onkeydown={key} />{/if}
  <Button size="sm" onclick={send}>{trusting ? "Trust" : "Continue"}</Button>
  {#if !machines.view.connecting}<Button variant="secondary" size="sm" onclick={machines.dismiss}>Cancel</Button>{/if}
</div>

<style>
  .asked {
    display: flex;
    flex-wrap: wrap;
    gap: calc(10px * var(--ui-scale));
    outline: none;
  }

  p,
  .asked :global(.field) {
    flex: 1 0 100%;
    margin: 0;
    font: var(--machine-md);
    color: var(--text-primary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
