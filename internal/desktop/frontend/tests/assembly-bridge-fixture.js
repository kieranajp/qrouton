import "../src/tokens/scale.css";
import { mount } from "svelte";
import Overlay from "../src/lib/assembly/Overlay.svelte";
import { checkRepos } from "./draft-check.js";

// ?fail=<method> makes that one bridge call reject and ?runners=none has it
// answer with nothing, which is how a workbench that cannot say what it runs is
// reproduced without a workbench.
const query = new URLSearchParams(location.search);
const failing = query.get("fail") ?? "";
const agents = query.get("runners") === "none" ? [] : [{ id: "claude", label: "Claude Code" }];

const calls = [];

window.wailsCall = async (name, ...args) => {
  calls.push({ name, args });
  if (failing && name.endsWith("." + failing)) throw new Error("no agent command");
  if (name.endsWith(".Begin")) return { ticket: "", entropy: "4f3a", generation: 3 };
  if (name.endsWith(".Prefixes")) return ["feat"];
  if (name.endsWith(".Runners")) return agents;
  if (name.endsWith(".Check")) return checkRepos(args[0]);
  if (name.endsWith("Orgs.List")) return ["acme"];
  if (name.endsWith(".Cached")) return [{ org: "acme", name: "api", default_branch: "main" }];
  if (name.endsWith(".Preview")) return "feat/thing-4f3a";
  if (name.endsWith(".Fetch")) {
    return {
      title: "Stage 2 blocker: Verifier 401s the Gympass partner integration",
      body: "The verifier rejects the partner response.",
      branchDescription: "verifier-401s-gympass-partner",
    };
  }
  if (name.endsWith(".Refresh")) return 0;
  return [];
};

mount(Overlay, { target: document.querySelector("#fixture"), props: { onClose: () => {} } });

window.bridge = {
  count: (method) => calls.filter(({ name }) => name.endsWith("." + method)).length,
  calls: () => [...calls],
};
