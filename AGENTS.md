# idf-next

## Maintaining idf-next

Maintainer docs live in `docs/`. Read them before changing anything under `src/` or `tests/`:

- `docs/design.md`: invariants, native vs delegated, decisions that look wrong but are not, conventions
- `docs/architecture.md`: data flows, directory layouts, the environment given to upstream tools
- `docs/status.md`: what was verified on which hardware, known limitations, open questions
- `docs/json.md`: proposal for `--json` output and a later `idf serve` RPC mode
- `docs/upgrading.md`: moving to new ESP-IDF / upstream tool versions / Rust crates, regression checks

The code is the source of truth. When a change alters behaviour, a layout, an environment variable,
a limitation or a verification result, update the matching doc in the same commit.

## The usage skill

`skills/idf-next/` is a product, not a maintainer doc. It is the Agent Skill that teaches coding agents
how to *use* `idf`; users install it with `npx skills add EdwinZhanCN/idf-next`. When a change alters
what users type or see (commands, options, idf.toml keys, error messages, interactive behaviour), update
`skills/idf-next/SKILL.md` and its `references/` in the same commit.

`.claude/skills/` is a local install of that skill and is git-ignored. Refresh it after editing the skill
with `npx skills add ./ -a claude-code -y`, and commit `skills-lock.json`. Don't mix in
`npx skills install`: it switches to symlinks via `.agents/skills/`, and a later `add` replaces those
with copies and leaves `.agents/` stale.
