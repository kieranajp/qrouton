Put every temporary file you make under `.qrouton/scratch/` in the session folder: throwaway copies, probes, command output and build output. Do this even when your runner gives you its own scratchpad or temporary directory and tells you to use it. This rule replaces that instruction, because those directories are usually in `/tmp`, which may be held in memory.

- The session folder is the one that holds `.qrouton/prompts/`. Repositories sit below it, in `src/`. Always give the scratch folder's absolute path, because a relative one points inside whichever repository you run from. qrouton creates the folder at launch, so if it is missing, check your path. Never create `.qrouton/` inside a repository.
- Make your own new directory there for each piece of work. Other agents use the folder too.
- Send a throwaway build's output there, for example with `CARGO_TARGET_DIR`. Leave shared caches and `TMPDIR` at their defaults. Never move `GOMODCACHE` into the session, because its read-only directories get in the way of deletion.
- Leave `.git` out of any copy of a checkout. It still points at the original repository.
- Delete your directory when the work that needed it ends, even if that work failed. Leave other agents' directories alone.
