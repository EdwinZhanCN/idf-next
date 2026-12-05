# idf-next

Design knowledge lives in two skills under `skills/` (Agent Skills format, installable with `npx skills add`), not in docs:

- `skills/idf-next-dev/`: invariants, architecture, non-obvious decisions, and what was verified on which hardware.
  Read its `SKILL.md` before changing anything under `src/` or `tests/`.
- `skills/idf-next-upgrade/`: bumping ESP-IDF, espflash and other upstream tools, plus the regression checks.

Edit skills only under `skills/`. `.claude/skills/` is an installed copy and is git-ignored.
Run `npx skills add ./ -a claude-code -y` on a fresh clone and after every skill edit. It refreshes the copy and
`skills-lock.json`; commit the lock file. Don't mix in `npx skills install`: it switches to symlinks via
`.agents/skills/`, and a later `add` replaces those with copies and leaves `.agents/` stale.

When a change alters behaviour, a layout, an environment variable, a limitation or a verification result,
update the matching skill text in the same commit. The code is the source of truth: if a skill disagrees
with the code, fix the skill.
