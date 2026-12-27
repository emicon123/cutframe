# Third-party skills

The skills in this folder are development tooling for Claude Code sessions. They are not part of
the Cutframe application or its installer. Some of them are third-party files that keep their own
licences; Cutframe's GPL-3.0-or-later licence does not apply to those.

| Skill | Source | Licence |
|---|---|---|
| `skill-creator/` | Anthropic, [anthropics/skills](https://github.com/anthropics/skills); locally extended (not upstream): `skills/skill-creator/references/writing-craft.md` (distils ideas from `obra/superpowers`, MIT, and `mattpocock/skills`, MIT), `skills/skill-creator/references/windows-powershell.md`, and small pointers in `skills/skill-creator/SKILL.md`, all in the `skill-creator/` folder | Apache-2.0, see `skill-creator/LICENSE.txt` |
| `graphify/` | [safishamsi/graphify](https://github.com/safishamsi/graphify) | MIT, see `graphify/LICENSE` |
| `mermaid/` | `SKILL.md`: added in commit `e32a003`; a web search (2026-11-29) found no published original, so it is treated as written for this project. `references/`: copies of the [Mermaid](https://github.com/mermaid-js/mermaid) syntax documentation | `SKILL.md`: GPL-3.0-or-later; `references/`: MIT, see `mermaid/references/LICENSE` |
| `software-design-excellence/` | Written for this project; summarises general software design topics (Clean Code, SOLID, design patterns) in its own words | GPL-3.0-or-later, as the rest of the repository |

Before adding another skill, check its licence and add a row here. A skill without a clear licence
does not belong in this public repository.
