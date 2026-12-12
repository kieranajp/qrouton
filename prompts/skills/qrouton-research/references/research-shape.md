# The shape of a research document

Frame and answer the questions in one document. Keep the frontmatter and
headings from `research-template.md`. During framing, describe the investigation
under `## Summary`. Replace the placeholder with one `##` heading per approved
question, verbatim and in order, followed by its context in a blockquote.
Each heading after the Summary becomes an accordion item. Add other sections
as needed before `## Open Questions`.

## Writing the findings

Rewrite the pinned Summary so an unfamiliar engineer can explain how the
system works without expanding the questions. Connect the key concepts and
highlight surprising behaviour or gaps that change the picture. Where helpful,
trace one operation across boundaries, showing who owns state, what changes
and where it can fail. Use a small diagram when clearer.

Replace each question's blockquote with its answer. A blockquote alone still
means unanswered. Write for someone retrieving that section months later
without the ticket, conversation or other sections. Name the relevant system
and behaviour. Explain why only where evidence supports it. Surface conventions
and exceptions when they matter. Cite the code a reader can check to see
whether the finding still holds.
