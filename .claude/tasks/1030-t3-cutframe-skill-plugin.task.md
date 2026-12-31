# Task 1030: MCP — Cutframe skill and Claude Code plugin

**Tier:** 3 · **Agents:** `architect`, `backend`, `devops` · **Depends on:** `0920`, `0990`, `1000`, `1004`–`1010` (all tools and recipes exist)
**Spec:** `docs/design/mcp-server.md`, `docs/design/mcp-recipes.md`, `docs/feature-catalog.md`, `.claude/skills/skill-creator/SKILL.md`, Claude Code plugin docs (`.claude-plugin/plugin.json`, `.mcp.json`), `AGENTS.md`

## Why

The connector gives a host the tools, but not the judgment of how to cut a talking-head video. A
well-written skill turns the toolset into repeatable montage workflows (highlights, captions,
translation, packaging, export). It must be authored and measured like a skill following the
`skill-creator` loop — not dumped as a long prompt.

## Features

No new catalog rows. The skill packages workflows that other rows add:
- `F4.12`, `F4.13` highlights and auto-edit (`0970` local, `1000` agent variant)
- `F4.20` titles, descriptions, hashtags (`0990`)
- `F3.07` translated captions (`1010`)
- `F4.22` media content search, `F4.04` auto enhance, `F4.21` smart cover, `F4.01` background removal, `F4.09` person effects, `F4.03` object removal (`1005`)
- looking at source files, scene cuts and auto edit (`1004`), text styles and templates (`1006`), beats and
  the mix (`1007`), stabilising, reframing and smooth slow motion (`1008`), the effect stack (`1009`)

## Scope

- **architect (skill content, owns the quality):** follow `.claude/skills/skill-creator/SKILL.md`:
  a trigger-oriented description in the third person ("Use when ... editing a video in Cutframe
  ..."), a short body with the essentials, and long recipes in `references/` (progressive
  disclosure). Do not duplicate the MCP tool schemas — those live in the tool descriptions; the
  skill says which tool in what order and what to check. Cover: inspect first (summary,
  transcript, frame, contact sheets of the source files before
  anything goes on the timeline, search media by content when looking for B-roll); project frame rate
  matched to the footage (`1003`); transcript → highlight
  ranges → markers → 9:16 → export Shorts; captions and a translated caption track; packaging text
  (title/description/hashtags/chapters) with a cover picked from suggestions; auto-edit to music;
  cleaning up footage (auto enhance, background removal and person effects, removing a small
  object); safe habits (small undoable steps, verify with `capture_frame_at`, wait on jobs via
  `get_job_status` and cancel a job that is no longer wanted, undo mistakes, never claim a model is
  downloaded — relay the actionable UI message when content search or cutout asks for one).
  English, no reference-product names.
- **devops:** repo layout as a Claude Code plugin (e.g. `plugins/cutframe/`):
  `.claude-plugin/plugin.json` (name, version synced to the workspace version at build/check
  time, description), `.mcp.json` launching the installed `cutframe --mcp` (decide Windows path
  resolution / user config), `skills/cutframe/SKILL.md` + `references/`. Add
  `.claude-plugin/marketplace.json` so the repo can be added as a marketplace and the plugin
  installed with one command; README section with both routes (plugin vs plain skill copy).
- **evaluation (mandatory before calling it done):** write the scenarios in
  `docs/design/mcp-skill-evals.md`: 6–7 realistic prompts across the workflows, in Polish and
  English, on real test media from `%CUTFRAME_TEST_MEDIA%`; include at least one scenario using the
  local AI tools (e.g. find B-roll by description, auto enhance, pick a cover, or remove a
  background/object) and one where the model is missing to check the actionable message; each run
  on at least one MCP host (Claude Code or Claude Desktop) with the skill and once without it
  (baseline). Score: does the scenario finish end-to-end without manual fixes, wrong/destructive
  tool calls or unnecessary undo; record the result table. Iterate on the skill until every
  scenario passes both runs with the skill and does better than the baseline. Also test triggering:
  prompts that must trigger and unrelated prompts ("zmień ustawienia", "napisz posta") that must not.
- **backend:** fix misleading MCP tool descriptions or errors found during the evals; otherwise
  no product code.

## Done when

- the plugin installs from the repo with the documented one command (manual check in Claude Code)
  and the skill triggers on the intended prompts, not on unrelated ones
- the eval table is recorded in `docs/design/mcp-skill-evals.md`; every scenario passes both
  with-skill runs and beats the baseline
- the skill follows the skill-creator conventions (concise body, details in `references/`,
  platform limits respected) and contains no reference-product names
- `pnpm check` passes; after any IPC change `pnpm bindings` is re-run and `ui/src/bindings.ts` committed
- architecture rules in `AGENTS.md` hold (model changes are undoable commands, no frames over JSON IPC, integer flicks, LGPL-only FFmpeg, no reference-product names or assets); no API keys or model calls in the app
