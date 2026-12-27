# Writing craft: wording that changes behaviour

Project addition to the upstream Anthropic `skill-creator` (not part of `anthropics/skills`). It
distils ideas from two MIT-licensed skills: `obra/superpowers` → `writing-skills` and
`mattpocock/skills` → `writing-for-agents`. The eval loop in `SKILL.md` stays the authority; this
file is for choosing the words before and while running it.

"Measured" below means measured on Claude-family models in those projects — treat it as a prior,
and let your own eval run decide.

## Pick the form that matches the failure

Classify what the baseline run did wrong before writing a line. The form that fixes one failure can
backfire on another.

| Baseline failure | Right form | Wrong form |
|---|---|---|
| Skips or violates a rule under pressure (knows it, does it anyway) | Explicit requirement + the rationalisations it uses + red flags (see "Pressure scenarios") | Soft guidance ("prefer…", "consider…") |
| Complies, but the output has the wrong shape (bloated, restated the prompt, buried the verdict) | A positive recipe or template: state what the output is and its parts, in order | A list of bans |
| Omits a required element from something it already produces | A REQUIRED slot in the template it fills in | A prose reminder near the template |
| Behaviour should depend on a condition | A conditional keyed to an observable predicate ("if the brief exists, point to it") | An unconditional rule plus exemption clauses |

Why prohibitions lose on shaping problems: under a competing incentive ("make it
self-contained"), the model negotiates with "don't X" and often produces *more* of X. A recipe
leaves nothing to negotiate — the output has the shape or it doesn't.

## Positive phrasing, no negotiation clauses

- State the target behaviour rather than the ban: naming the forbidden thing activates it. Keep a
  prohibition only as a hard guardrail you cannot phrase positively, and pair it with the positive
  target.
- **Nuance clauses** ("unless it matters", "don't overdo it") reopen the negotiation. If there is
  a real exception, express it as its own condition on something observable.
- **Exemption clauses** ("this doesn't apply to code blocks") don't scope — the rule still reaches
  the exempt case. Restructure so the rule cannot reach it.

## Micro-test a wording before a full eval run

A full with/without-skill eval is the gate, but it is slow. First test the wording itself:

1. Use a realistic context: the system prompt is the full skill (or prompt template) where the
   guidance will live, not the line in isolation; the user message is a task that tempts the
   failure.
2. Always include a **no-guidance control**. If the control does not fail, there is nothing to
   fix — stop.
3. One fresh-context sample per call, **5+ reps per variant**. Single samples lie.
4. Read every flagged match by hand. Template echoes and quoted counter-examples look like hits to
   a script; automated counts overstate both failure and success.
5. **Variance is a signal.** When wording lands, the reps converge on one shape. Five different
   interpretations across five reps means the wording is not binding — tighten the form before
   adding words.

Micro-tests check wording. They do not replace the with/without-skill runs in `SKILL.md`, and they
do not replace pressure scenarios below.

## Pressure scenarios (discipline skills)

For skills that enforce a rule rather than teach a technique, test compliance under combined
pressure: time, sunk cost, authority, exhaustion. Run a baseline **without** the skill first, record
the agent's exact rationalisations verbatim, then write counters for those specific ones. Add a
rationalisation table (excuse → reality) and a short red-flags list. Re-test until it holds under
the strongest combination.

## Pruning and editing an existing skill

- **No-op test:** does the line change behaviour versus the model's default? If not, delete the
  whole sentence — trimming its words doesn't help.
- **One meaning in one place.** Repeating a detail inflates its prominence above its real rank and
  creates two places to maintain. (A repeated *leading word* is the deliberate exception.)
- **Leading word:** anchor a behaviour to one compact word the model already knows ("tight",
  "red") and repeat the word, not its definition. It focuses attention in the body and links
  prompts, docs and the skill when it appears in a description or pointer.
- **Cache vs lookup:** leave out what the environment already answers cheaply (commands, file
  layout, `--help`). Write down the unwritten convention, the reason behind a choice and the gotcha
  no config file admits.
- **Check duplicates and workflow summaries in the description.** The description is a pointer,
  not a précis; a step list there can be followed instead of reading the skill. Name the capability
  and the concrete triggers; add a short "Don't use for …" only against a real near-miss.
- **Completion criteria:** every step ends in a checkable condition. Where thoroughness matters,
  make the criterion exhaustive ("every changed model accounted for").
- **Pointers:** front-load the trigger word; one trigger per genuinely distinct branch (synonyms
  for one branch are one branch).
