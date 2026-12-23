<script>
  import OverviewPane from "../src/lib/overview/OverviewPane.svelte";

  const repos = [
    { name: "acme/web", role: "editing", measured: true, commits: 2, insertions: 74, deletions: 35 },
    { name: "acme/payments", role: "editing", measured: true, commits: 0, insertions: 12, deletions: 4 },
    { name: "acme/docs", role: "reference", measured: true, commits: 0 },
  ];
  /** @typedef {import("../src/lib/overview/pulls.js").PullRequestList} PullRequestList */
  /** @typedef {import("../src/lib/overview/brief.js").SessionBrief} Brief */
  /** @typedef {import("../src/lib/overview/todos.js").TodoDocument} TodoDocument */
  /** @type {{summary: import("../src/lib/overview/summary.js").SessionSummary, pullRequests: PullRequestList,
   * brief: Brief, todoDocuments: TodoDocument[]}} */
  let { summary, pullRequests, brief, todoDocuments } = $props();
  window.pushBrief = (text) => brief = { text, plainText: false, at: new Date().toISOString() };
  let added = $state(0);
  window.overviewAdded = () => added;
</script>

<OverviewPane slug="fixture" active={true} root="/s/checkout" {summary} {pullRequests} {brief} {todoDocuments} {repos} onAddRepos={() => added++} />
