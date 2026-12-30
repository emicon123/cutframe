# Task 1270: Connector platform — opt-in providers, credential vault and licence records

**Tier:** 5 · **Agents:** `architect`, `backend`, `frontend` · **Depends on:** `0700` (jobs), `1150` (OAuth/credential-store pattern), `1170` (provider keys/stock client pattern)
**Coordinate with:** `1280` (licensed libraries), `1300` / `1330` (AI services), `1310` (cloud storage), `1320` (publishing connectors), `1160` (data-only effect packs)
**Spec:** `docs/feature-catalog.md` (`F5.14`), `AGENTS.md`, ADR-0003, `docs/design/preferences.md`, `docs/design/mcp-server.md`

## Why

Cutframe ships no paid content, no accounts and no Cutframe keys — and should keep it that way. But a
user who already pays for a stock/music/animation library, cloud storage or AI API should be able to
connect that account to Cutframe if they want, and ignore it completely if they do not. This needs a
common, secure, opt-in connector layer: disabled by default, credentials only in the OS vault,
explicit network consent, and a licence/provenance record so imported assets remember where they came
from. Every connector task (`1280`, `1290`, `1300`, `1310`, `1320`, `1330`) plugs into this layer
instead of inventing its own settings, secrets and permissions.

## Features

- [ ] `F5.14` Connector platform: opt-in provider framework with OS-vault credentials, per-connector
  consent and network guard, capability adapters, connector manager UI and licence/provenance
  records on imported/generated assets.

## Scope

### Architect first

Write `docs/design/connectors.md` (linked from Preferences/architecture docs):

- Connector model: built-in adapters (code shipped with Cutframe, audited) with a manifest of
  capabilities; no third-party executable plugins (data-only packs stay `1160`), no downloaded code.
  Connector states: not configured, connected, needs re-auth, error, disabled; enable/disable/remove.
- Credential vault: API keys, OAuth tokens/refresh tokens and personal tokens in the OS credential
  store (Windows Credential Manager / macOS Keychain) — the same maintained crate/path chosen for
  `1150`; never in project files, app config JSON, localStorage, logs, crash output or backups.
  Document key rotation, disconnect/delete and per-connector namespacing.
- Network policy: app stays offline until the user enables a connector and starts an action; show
  which provider, what data is sent (media/text/binary) and the provider's terms/privacy link before
  the first request; no background polling unless a job is active; rate limits, timeouts, retries,
  cancellation; no Cutframe proxy or account.
- Licence/provenance schema: provider id, account label (not secret), asset id/URL, licence/plan
  name as supplied or entered by the user, attribution text, author, retrieved date and usage notes;
  optional on assets, survives project save/reopen/collect, copied into export details/credits when
  relevant. Cutframe cannot verify a third-party licence — the user confirms they hold the rights;
  the UI must say so and link to the provider's licence page. Removing a connector deletes
  credentials/cache but never the user's imported project media.
- Local source pattern: a read-only watched/synced folder connector for providers without an API
  (indexing, refresh, metadata sidecars) shared by licensed libraries and cloud folders.
- Policy: no Cutframe reselling, no licence sharing, no DRM/subscription circumvention, no secrets
  or paid content in the repo/installer.

### Backend

- Connector registry/config store (non-secret settings only), credential vault trait with Windows
  and macOS implementations or the crate chosen by `1150`, network guard/client builder with
  timeouts and cancel, adapter trait/commands to list connectors, connect/disconnect/test, capability
  dispatch, provenance/licence store and metadata lookup attached to media/asset records (schema
  migration if a project field is added), clear error kinds.
- Tests: vault mock proves no secret reaches config/project/logs; disabled connector cannot make a
  request; connect/disconnect/remove cleans up; provenance round-trips through save/reopen/collect;
  fake adapter integration; IPC changes regenerated with `pnpm bindings`.

### Frontend

- Preferences → **Connectors** (or Integrations) page: cards for each available connector with
  status, Connect / Sign in / Enter key / Choose folder, Test, Disable, Disconnect and Remove, plus
  links to setup/terms/privacy and what data is sent. Keys never shown again after saving; clear
  offline/not-configured states; all actions keyboard reachable.
- Shared components: connect dialog, credential form, status badge, licence/provenance badge and
  attribution copy action used by the connector tasks; PL/EN strings in `pl.ts`; Vitest for
  components/state; e2e with a fake/local connector covering connect → use → disconnect.

## Non-goals

- No Cutframe accounts, sign-in service, marketplace, payment processing, resale, subscription
  management or licence verification with providers.
- No secrets/API keys/paid content/third-party binaries in the repository or installer.
- No arbitrary downloaded code/scripts/DLL plugins (effect packs are data-only, `1160`).
- No telemetry; no network request without an explicit user action.

## Done when

- The connector manager lists built-in connectors (at least a fake/local test connector and the
  shared folder source), saves credentials only in the OS vault, blocks requests while disabled or
  offline, and shows a clear consent/terms step before the first external request.
- A connector adapter can be registered and used by the follow-up tasks without duplicating vault,
  settings, network or provenance code; a fake provider round-trips an imported asset with licence
  metadata through save/reopen/collect and export credits.
- Disconnect/remove deletes credentials and caches, leaves project media intact, and no secret
  appears in config, project files or logs.
- `docs/design/connectors.md` is committed and linked; `pnpm check` passes; `pnpm bindings` is
  re-run after IPC changes; `F5.14` and cross-referenced rows updated in `docs/feature-catalog.md`;
  PL/EN complete; architecture rules in `AGENTS.md` hold (no frames over JSON IPC, integer flicks,
  LGPL-only FFmpeg, no reference-product names/assets).
