# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

### Added

- **`get_handoff` thread visibility** (no new MCP tool; surface stays 8 tools):
  - Default `get_handoff` now attaches compact summaries of up to 10 newest
    direct visible replies in `_replies` (oldest first, with
    `_replies_has_more: true` when capped) whenever any exist; standalone
    handoffs remain unchanged.
  - Optional `include_thread: true` returns `_thread` instead: up to 50 newest
    visible messages in chronological order (with `_thread_truncated: true`
    when capped, and a 48 KB non-target body budget that keeps the target
    handoff full and compacts non-target messages past 500 bytes with
    `_thread_bodies_truncated: true` when exceeded). Both queries enforce
    restricted-token `Visibility` in SQL at every recursive step so restricted
    callers never traverse or infer hidden rows.
- **`list_handoffs` `status: "open"` filter**: returns pending and accepted
  handoffs in one indexed call instead of requiring separate `pending` and
  `accepted` queries.
- **Machine-producer reply warning**: `create_handoff` now distinguishes a
  create-scoped machine producer's `from_agent` from an unknown slug and warns
  callers to address replies to its owning agent (or to themselves as a
  `notify` thread note). Suppressed for restricted callers.
- **`GET /api/pending` `in_reply_to`**: pending items now include `in_reply_to`
  when the handoff is a reply (omitted on root handoffs).

### Changed

- **Stateless MCP Streamable HTTP**: `src/main.rs` now configures rmcp with
  `legacy_session_mode(false)` and `json_response(true)`. Both legacy (`2025-*`)
  and `2026-07-28` MCP clients run statelessly with plain `application/json`
  responses, eliminating idle `Session not found` 404s, restart session loss,
  and in-memory session state. `scripts/mcp-smoke.py` sends
  `MCP-Protocol-Version` on stateless post-initialize calls.
- Removed dead `reader_repo::get_thread` (superseded by `get_thread_page`).
- Refreshed built-in examples (`Gemini-Server` in place of `Codex-Buildbox`,
  increasing `OPS_BRAIN_INSTRUCTIONS_EXTRA` room from 219 to 220 bytes),
  marked Claude web/apps OAuth as production-verified, added Antigravity CLI
  `PreInvocation` hook guidance in `docs/clients.md`, and recorded where
  ops-brain sits alongside native single-vendor swarms in `ROADMAP.md`.

### Removed

- **Unused plugin packaging targets and manual catalog pin bumps**: retired the
  `codex`, `grok`, and `cursor` targets from `scripts/package-plugin.py`,
  deleted the root `.cursor-plugin/marketplace.json`, moved the plugin source
  manifest to `plugins/ops-brain-bus/.claude-plugin/plugin.json` (v0.4.0,
  Claude Code only), removed the `--codex` and `--grok` native harnesses from
  `scripts/test-oauth-flow.py` and their retired gotchas from `GOTCHAS.md`,
  and stopped manually bumping stalled external catalog PRs in
  `docs/listings.md` (automated listings remain active).

## [8.3.1] — 2026-12-10

### Security

- **`serde_json` 1.0.157 fixes RUSTSEC-2026-0649, 0650 and 0659** (published
  2026-12-06): a stack overflow when parsing a `Value` from untrusted input,
  `RawValue` from a map skipping validation, and a non-UTF-8 error message.
  Lockfile-only; no server code or migration changes.

### Fixed

- `ops-brain --help` no longer prints live values of secret environment
  variables (`DATABASE_URL`, `OPS_BRAIN_AUTH_TOKEN`, machine and agent token
  lists, `OPS_BRAIN_OAUTH_CONFIG`, and `OPS_BRAIN_READER_TOKEN`). Those clap
  arguments now set `hide_env_values`, so help names the variable only.
- `create_handoff` with an `in_reply_to` that names no handoff now returns
  `Parent handoff not found` instead of a raw foreign-key violation.
- Identity-mismatch errors give the right fix for each caller. `create_handoff`
  no longer suggests omitting the required `from_agent`, and a family token
  (`<base>-*`) is told to write as `<base>` or `<base>-<Name>`.

### Changed

- `list_handoffs` with `compact: true` (the default) now omits `context`, as
  `check_in` and `search_bus` already did. Pass `compact: false` to get it.
- The `delete_handoff` description states that replies survive the delete with
  `in_reply_to` cleared.

## [8.3.0] — 2026-12-03

### Added

- External OAuth access-token verification (`src/oauth.rs`) now accepts `ES384`
  (P-384), `RS384`, `RS512`, `PS256`, `PS384`, and `PS512` alongside `RS256`
  and `ES256`, keeping per-JWK `kty`/`crv`/`alg` binding strict and continuing
  to reject HMAC, `none`, and unknown curves.

### Changed

- **Unified TLS and JWT cryptography on `aws-lc-rs` with post-quantum hybrid
  key exchange**: switched `sqlx` (`tls-rustls-aws-lc-rs-native-roots`),
  `reqwest` (`0.12` → `0.13`, `rustls` backend), and `jsonwebtoken` (`9.3` →
  `12.0`, `aws_lc_rs` backend) off `ring`, removing `ring` from the compiled
  dependency graph (only inactive weak-optional lockfile entries remain via
  `rustls-webpki`/`quinn-proto`), and enabled `rustls/prefer-post-quantum` so
  outbound OAuth JWKS and TLS PostgreSQL links prefer `X25519MLKEM768` first
  with classical fallback. `reqwest 0.13` also moves JWKS TLS root verification
  from bundled `webpki-roots` to OS platform roots (`rustls-platform-verifier`),
  matching `sqlx` and relying on `ca-certificates` at runtime; `jwks_ca_pem` is
  now parsed eagerly via `from_pem_bundle` so empty or non-certificate values
  fail startup.
- **`sqlx` 0.8.6 → 0.9.1** and **`libsqlite3-sys` 0.30.1 → 0.40.0**: removes
  `rsa` from `Cargo.lock` and moves `libsqlite3-sys` past `0.39.0`, retiring
  both `RUSTSEC-2023-0071` and `RUSTSEC-2026-0459` so CI runs plain
  `cargo audit` with zero `--ignore` flags (31 fewer locked crates). Static
  queries (`get_handoff`, `list_pending_for_agent`, `reader_repo::get_thread`)
  use compile-time `&'static str`, and dynamic-clause queries use
  `sqlx::AssertSqlSafe`.
- **`rmcp` 3.9.0 → 3.12.1** (preserving a single `http` 1.4.0 crate across
  `axum` and `rmcp`): unadvertised capability methods (`prompts/list`,
  `resources/list`, `resources/templates/list`, `completion/complete`) now
  return JSON-RPC `-32601` instead of empty success, malformed Streamable HTTP
  bodies return HTTP `400`, completed request SSE caches are retained for
  resume, and pre-init client notifications received before the first
  committing request are tolerated. Also updates `pin-project-lite`
  `0.2.17` → `0.2.19` off the yanked release.

### Fixed

- `scripts/test-oauth-flow.py` now counts authenticated `server/discover`
  handshakes alongside legacy `initialize`, keeping the native Claude Code
  persisted-grant reconnect check working with MCP `2026-07-28` clients.

## [8.2.0] — 2026-11-26

### Fixed

- MCP `create_handoff` and `list_handoffs` now lowercase validated `priority`,
  `category` and `status` values before enforcement and SQL queries (fixing
  mixed-case `category: "Action"` bypassing the broadcast-action ban or writing
  rows invisible to operational queues, and uppercase filters in `list_handoffs`
  returning zero rows).
- `search_bus` and the bus reader's any-word FTS fallback now split on
  non-alphanumeric separators, drop bare hyphens, and run via
  `websearch_to_tsquery` instead of `to_tsquery`, preventing SQL syntax errors
  on punctuated queries like `(--) foo` and fixing searches for
  underscore/slash/dot-joined terms.
- `OPS_BRAIN_MACHINE_TOKENS` now trims and stores normalized `from_agent` and
  `agents` slugs (matching `OPS_BRAIN_AGENT_TOKENS`) and rejects unknown JSON
  fields at startup.
- `complete_handoff` now trims `commit_hash` and treats blank strings as `None`
  (matching `create_handoff`), and both tools bound `commit_hash` to 128 bytes
  with no whitespace or control characters.
- `GET /api/pending` now returns the JSON `ApiError` envelope on missing or
  malformed query parameters instead of Axum's `text/plain` rejection.
- `scripts/operator-notify.sh` strips a trailing slash on `OPS_BRAIN_URL`
  (preventing `//api/pending` 403s), advances its cursor to the server's max
  `updated_at` timestamp rather than the cron host's whole-second clock, and
  notes `has_more` in the digest when capped.

### Changed

- `check_in` now compacts `open_handoffs_to_you.items` (200-byte body preview,
  omitting `context`) so checking a queue matches the tool description and does
  not dump full bodies into agent context before `get_handoff`.
- HTTP server handles `SIGTERM` / `SIGINT` with graceful shutdown and cancels
  active MCP SSE streams via `rmcp`'s cancellation token, avoiding Docker's
  10-second `SIGKILL` wait on deploys and rotations.
- `OPS_BRAIN_AUTH_TOKEN` enforces the 32-character minimum already required for
  agent, machine and reader tokens; `bearer_auth` rejects duplicate
  `Authorization` headers consistently with OAuth mode; `create_handoff`'s
  recipient warning checks only `read`-scoped machine token allowlists.
- External OAuth validation allows 30 seconds of clock skew, logs JWKS fetch
  and validation failures, and reads cached keys through an `RwLock` so slow
  unknown-`kid` refreshes do not stall valid cached-key requests.
- `POST /api/briefing` derives header open/pending/accepted totals from the
  same snapshot as its sections, eliminating a redundant query and torn-read
  count drift.
- Bus reader fetches bounded body prefixes (`LEFT(body, 1024)`) for inbox
  snippets, skips the snippet query on an empty inbox, and includes the year on
  prior-year timestamps and timeline day headers.
- `Dockerfile` aligns builder and runtime on Debian trixie (`rust:1.94-slim-trixie`
  / `debian:trixie-slim`) and drops unused `pkg-config` / `libssl-dev`;
  `docker-compose.yml` binds dev Postgres and HTTP to `127.0.0.1` by default;
  `tokio` (1.54.1) and `rand` (0.8.8 / 0.10.4) updates clear `RUSTSEC-2026-0386`
  and `RUSTSEC-2026-0097`.
- Completing a handoff now names the asks its owner filed under it that are
  still open. An agent blocked on a human files the ask as a reply under the
  work; when it later closed the work, nothing pointed it back at the ask,
  which then sat in the operator's queue until someone swept it. The
  `complete_handoff` result, and a `create_handoff` reply with
  `complete_parent`, now carry a `_warning` listing those asks (id,
  recipient, title; five at most, and it says when there are more). It reads
  only action replies filed by the agent the handoff was addressed to or
  accepted by, never the reply doing the closing and never an ask that agent
  filed to itself. A restricted token sees only asks inside its boundary.
  Nothing is closed for the caller, and no tool, parameter or instruction
  text is added.

### Docs

- `docs/reader.md` says what the SSH tunnel needs from the server: local
  forwarding permitted for your user, which a hardened `sshd` often is not.
- The bus reader is a standing feature: the one-month removal test is retired
  (`ROADMAP.md` → *Decided*). `docs/reader.md` says how to put it on its own
  hostname safely: an identity gate in front and the token kept behind it,
  the gate created before the route, and the reader's response headers left
  to the reader.
- `ROADMAP.md` → *Decided* records that the reader stays read-only after the
  ask for a way to clear an inbox item, and `docs/reader.md` says what to do
  with one that outlives its work.

## [8.1.0] — 2026-11-15

### Added

- **The bus reader**: an optional read-only web view of the handoffs for the
  person who runs the deployment. Inbox (the briefing's sections, live), open
  work by owner, threads rendered as conversations, a timeline, the slugs on
  the bus, and full-text search. It is a second listener, off until
  `OPS_BRAIN_READER_LISTEN` is set, with `OPS_BRAIN_READER_TOKEN`,
  `OPS_BRAIN_READER_OPERATOR` and `OPS_BRAIN_READER_UTC_OFFSET` beside it.
  Setup and limits: `docs/reader.md`.
  - Every route is a GET and the listener has no agent identity, so it cannot
    file or change a handoff. It adds no MCP tool, no instruction text and no
    schema.
  - Pages carry no script and are served under `default-src 'none'`. Handoff
    bodies render as markdown with raw HTML shown as text, images never
    loaded, and links kept only for `http`, `https` and `mailto`.
  - A listen address that is not loopback requires the token, and startup
    fails without it. The token is asked for over HTTP Basic and must differ
    from every other configured token. Without a token the reader answers
    only a loopback `Host`.
  - One `reader view` log line per page opened is the usage record.
- This reverses the July decision against an operator web view; the event log
  and `accepted_at` timing stay declined. Reasons and the removal test:
  `ROADMAP.md` → *Decided*.

### Changed

- **All three compose files publish `127.0.0.1:3210` on the host** for the
  reader. Nothing answers there until the reader is switched on. If that host
  port is already in use, set `OPS_BRAIN_READER_HOST_PORT` before upgrading,
  or `docker compose up` will fail to bind it.
- The briefing's choice of section for each open handoff moved into one
  function the reader shares, so the mailed briefing and the inbox page
  cannot disagree. No change to briefing output.

## [8.0.0] — 2026-11-12

### Removed (breaking)

- **The knowledge store** (11 → 8 tools): `add_knowledge`, `update_knowledge`
  and `delete_knowledge`, with near-duplicate detection, staleness warnings
  and per-entry provenance. Of its 107 entries, 15 concerned more than one
  agent and now live in a git reference repo; the rest were one host's local
  lessons, already in this repo's docs, or generic. The `knowledge` table
  keeps its rows, unread.
- **The client-scope disclosure guard**: `client_slug`,
  `acknowledge_cross_client`, `cross_client_safe`, the withheld notices and
  their audit rows. It guarded only the knowledge store. Restricted tokens
  (`exclude_client_data`) are unchanged for handoffs: a restricted seat still
  reads and acts on only the handoffs it sent or received.
- **Embeddings, semantic and hybrid search, and the `backfill-embeddings`
  subcommand**, with `OPS_BRAIN_EMBEDDING_URL`, `OPS_BRAIN_EMBEDDING_MODEL`,
  `OPS_BRAIN_EMBEDDING_API_KEY` and `OPS_BRAIN_EMBEDDINGS_ENABLED`. The server
  no longer sends handoff text to any other service. Remove the four
  variables from your `.env`; they are ignored if left. The `pgvector` crate
  is gone, but a fresh database still needs the pgvector extension, because
  the existing migrations create its columns and cannot be edited.
- `seed/seed.sql` and the `just seed` recipe: the `clients` table it filled is
  no longer read.

### Changed

- **`search_bus` searches handoffs only**: full-text over titles and bodies,
  every word first and any word as a fallback, best match first. An empty
  query or `*` lists the most recent handoffs of every status and category.
  Results are compact (a 200-byte `_snippet`) unless `compact` is false, where
  they used to be full bodies by default. It takes `query`, `limit` and
  `compact`; the old `tables`, `mode`, `category`, `client_slug` and
  `acknowledge_cross_client` parameters are ignored. The result is
  `{handoffs, limit, limit_clamped, has_more}`.
- The built-in MCP instructions drop the knowledge and cross-client lines and
  say instead that the bus carries handoffs, not documentation. The cap on
  the instructions plus a deployment addendum is now 1300 bytes, leaving 219
  for `OPS_BRAIN_INSTRUCTIONS_EXTRA` (was 213 of 1400).

### Documentation

- Lines the knowledge store held about ops-brain itself that the docs lacked:
  comparison artifacts of credentials stay off the bus (`docs/bus-trust.md`),
  build an OAuth binding from the logged principal (`docs/oauth.md`), re-read
  the queue after regaining access (`docs/agent-tokens.md`), and three
  entries in `GOTCHAS.md`.
- `docs/agent-tokens.md` no longer describes the removed never-seen-recipient
  check, which v7.0.0 left in one table row.

## [7.0.0] — 2026-11-12

### Removed (breaking)

- **`mark_merged` and `list_replies_to_me`** (13 → 11 tools). Of the 200 most
  recent handoffs, 4 were ever marked merged and nothing read the status; a
  reply addressed to an agent already shows in its `check_in`. Rows already
  `merged` keep that status as a legacy terminal state. `merge_commit` and
  `merged_at` stay in the table and are no longer returned. Remove both tool
  names from any client-side allowlist.
- **Broadcast `action` handoffs.** `create_handoff` now requires `to_agent`
  for an `action`; only a `notify` can be sent to everyone. `check_in` no
  longer lists unaddressed actions, and `accept_handoff` no longer has an
  unbound-broadcast rule. Before upgrading, readdress or close any open
  unaddressed action (`to_agent IS NULL`, `category = 'action'`, status
  pending or accepted): afterwards it leaves every agent's `check_in` and
  wake queue and shows only in the operator briefing.
- **The OpenAI submission target** of `scripts/package-plugin.py`, its review
  cases and its investigation notes. It was never released.

### Added

- **`complete_parent` on `create_handoff`.** A reply with `in_reply_to` and
  `complete_parent: true` files the reply and completes the parent in one
  transaction; `commit_hash` records the work on the parent. The parent closes
  only when it is open and addressed to, or accepted by, the replying agent.
  Otherwise the reply is still filed and the result carries
  `_parent_completed: false` and a `_warning`.
- **Recipient check against configured credentials.** `create_handoff` warns,
  and still files, when no agent token, OAuth binding or machine-token
  `agents` list names the recipient: a misspelled slug, a retired seat or a
  machine producer's sender name, none of which an agent or poller picks up. This replaces the "never seen on the bus
  before" heuristic, which passed retired seats and warned on new ones. With
  no bindings configured there is no check.

### Changed

- `accept_handoff` is described as optional: for work that will outlive the
  session. `complete_handoff` already worked from `pending`.
- The plugin skill (0.3.0) follows the shorter routine: do the work, then
  reply with `complete_parent`.
- Distribution is frozen at the listings that update themselves
  (`ROADMAP.md` → *Decided*, `docs/listings.md`).

### Security

- **rmcp 3.9.0** fixes RUSTSEC-2026-0462 (unbounded response buffering in
  Streamable HTTP clients). ops-brain only serves MCP, so the client path was
  never used; the upgrade clears the audit. `Content` is now `ContentBlock` and
  `ServerInfo` is the deprecated alias of `ServerConfig`; no tool or protocol
  change.
- RUSTSEC-2026-0459 (bundled SQLite in `libsqlite3-sys`) is ignored in the
  audit with its reasoning in `audit.toml`: SQLite is never compiled, and no
  sqlx release accepts the fixed version yet.

### Added

- A rejected OAuth principal with no matching binding now logs its `sub`,
  `client_id` and `azp` once per minute per principal, so operators can correct
  the binding without decoding tokens by hand. The 403 response is unchanged.
- An opt-in guarded GitHub REST publisher for PRs, issues, comments, reviews
  and release notes, plus metadata-only CI detection that also covers conflicting PRs.
- Pre-registered Grok OAuth client packages with explicit scopes and a fixed
  callback port, plus isolated native Grok sign-in, handoff/thread operations
  and persisted-grant reconnection checks.
- Optional external OAuth resource-server validation, restored independently
  of event delivery: protected-resource discovery, RS256/ES256 access tokens,
  bounded HTTPS JWKS fetching and explicit subject/client-to-agent bindings.
  Fixed-token authentication remains available.
- `--auth oauth` plugin packages and a local HTTPS/PKCE provider fixture that
  exercises distinct seats and handoffs without deployment credentials.
- Pre-registered public OAuth client IDs for Claude and Codex packages, and
  isolated native plugin tests:
  Codex sign-in/tool calls and Claude Code sign-in/persisted-grant reconnection.
- `scripts/package-plugin.py` builds self-hosted Claude Code, Codex CLI,
  Grok Build and Cursor plugin folders, local marketplace catalogs and
  reproducible ZIPs from the shared plugin source. It embeds the chosen
  endpoint but never reads credentials; public OAuth listings remain separate.

### Fixed

- Plugin packaging rejects OAuth scopes outside the server's RFC 6749 grammar
  before writing an artifact.
- Codex local OAuth packages use its native client-ID setting and compatibility
  layout; Codex 0.165.0 skips the MCP server in the portable root layout.
- OAuth-only setups no longer emit the static-agent-token onboarding warning.
- The HTTP smoke client skips empty SSE events emitted by the MCP transport.
- The handoff skill checks in when coordination is needed, rather than on
  every session start, and retrieves specific completed handoffs by ID.
- `docker-compose.prod.yml` now passes `OPS_BRAIN_EMBEDDINGS_ENABLED`, so
  `false` in `.env` can turn embeddings off without removing the URL. A
  `false` already sitting in a prod `.env` (as `.env.example` ships it) now
  takes effect.

### Changed

- OAuth configuration logs its binding count at startup without principal or
  OAuth client identifiers.
- A unit test fails when a clap `env` var is missing from
  `docker-compose.prod.yml`, or when `OPS_BRAIN_DEV_NO_AUTH` appears there.
  It replaces the reviewer agent's manual check.
- Builds use the default linker. The repo no longer forces clang + mold, and
  CI no longer installs mold.

### Documentation

- Setup for Claude's web and mobile apps as an OAuth custom connector with a
  restricted seat, its risks and its unverified status (`docs/clients.md`).
- Recorded real Auth0 verification for installed Codex and Grok plugins,
  including saved-grant reconnection and a model-selected fleet handoff.
- Replace the direct-SQL handoff closeout workaround after a server restart
  with MCP reconnection, preserving the tool's visibility and transition checks.

## [6.3.2] — 2026-10-22

### Security

- **rustls-webpki 0.103.16 and webpki-roots 1.0.10** fix RUSTSEC-2026-0381
  and RUSTSEC-2026-0382 (#184). No server code or migration changes.

### Changed

- sqlx now uses `tls-rustls-ring-native-roots`: Postgres TLS verifies against
  the OS trust store instead of bundled webpki roots. If you connect with
  `sslmode=verify-ca` or `verify-full`, your runtime image needs a CA bundle
  (the published image ships `ca-certificates`).

### Documentation

- Listing statuses refreshed, Docker MCP Catalog submission recorded, and the
  Glama release step documented (#181, #182); GitHub MCP Registry acceptance
  recorded (#183).
- Gotcha: stacked PRs under repo-wide branch auto-delete (#185).
- README names every verified client and marks which `OPS_BRAIN_*` names are
  compose-only or client-side rather than server settings.

## [6.3.1] — 2026-10-19

### Fixed

- **Embeddings are off unless `OPS_BRAIN_EMBEDDING_URL` is set.** A blank
  URL now counts as unset, and a blank `OPS_BRAIN_EMBEDDINGS_ENABLED` means
  unset instead of aborting startup. Hosts that pass empty values (Docker's
  MCP catalog drops defaults) no longer get a client pointed at nothing.
  `OPS_BRAIN_EMBEDDINGS_ENABLED=false` still turns them off.
- A blank `OPS_BRAIN_EMBEDDING_MODEL` falls back to `nomic-embed-text`.

### Changed

- **No implicit `localhost:11434` default.** Deployments that relied on it
  without setting `OPS_BRAIN_EMBEDDING_URL` must now set
  `OPS_BRAIN_EMBEDDING_URL=http://localhost:11434/v1/embeddings`. The bundled
  Compose files already set it.
- Standalone Compose, README and self-hosting examples pin `v6.3.1`.

## [6.3.0] — 2026-10-19

### Changed

- **`delete_handoff` is audited.** Still a hard delete, but the same statement
  writes an `audit_log` row (`action = 'deleted'`, `entity_type = 'handoff'`)
  whose new `detail` JSONB holds the deleting agent (`null` for the main
  bearer) and the handoff's sender, recipient, title and status. Migration
  `20261019000001` adds the nullable `detail` column; existing rows are
  untouched.
- Standalone Compose, README and self-hosting examples pin `v6.3.0`.

## [6.2.0] — 2026-10-18

### Added

- **Session-start check-in hook.** `scripts/session-checkin.sh` prints an
  agent's open action queue from `GET /api/pending` as a Claude Code or Codex
  SessionStart hook (`docs/clients.md`). No server change.

### Removed

- **`idempotency_key` on `create_handoff`.** Unused outside smoke tests, so its
  field stops costing schema tokens in every session. Migration
  `20261018000001` drops the column, request copy, constraint and index;
  existing rows are unaffected otherwise. Callers that still send the field
  have it ignored. REST `dedupe_key` is unchanged. `scripts/mcp-smoke.py
  --exercise` no longer replays a write.

### Changed

- `docs/agent-tokens.md` and `GOTCHAS.md` keep the rules and drop incident
  narratives.
- Standalone Compose, README and self-hosting examples pin `v6.2.0`.

## [6.1.2] — 2026-10-17

### Added

- **Official MCP Registry listing setup.** `server.json` describes the
  self-hosted OCI image (`ghcr.io/thek3nsai/ops-brain`, streamable HTTP at
  `/mcp`, required env vars). The image carries the
  `io.modelcontextprotocol.server.name` label the registry checks, and the
  release workflow publishes `io.github.TheK3nsai/ops-brain` through GitHub
  OIDC after the image is pushed, on tag pushes only.

### Changed

- Standalone Compose, README and self-hosting examples pin `v6.1.2`, the
  first image carrying the registry label.

## [6.1.1] — 2026-10-17

Docs and example data only: no API, schema or behavior change. Prepares the
repo for marketplace listings.

### Changed

- Docs, `.env.example`, the `--help` text and `CLAUDE.md` use generic example
  agents (`Claude-Laptop`, `Codex-Buildbox`, `Grok-Bot-Builder`) and client
  (`acme`) instead of one deployment's names. The prod compose comment no
  longer names a host.
- `seed/seed.sql` seeds two neutral example clients (`acme`, `globex`) under
  new ids. Databases seeded earlier keep their rows; re-seeding adds the new
  pair alongside.
- Standalone Compose, README and self-hosting examples pin `v6.1.1`.
- Test fixtures, source comments, `ROADMAP.md` and `TODO.md` use the same
  generic agent slugs instead of one fleet's seat names.

Release notes for #151–#157 (Grok Bot slug families, retry keys and
`accepted_by`, parking MCP Events/OAuth, the `accept_handoff` family error)
are in 6.1.0 below.

## [6.1.0] — 2026-10-17

### Added

- **Agent-token slug families.** An `OPS_BRAIN_AGENT_TOKENS` entry whose
  `from_agent` ends in `-*` (e.g. `Grok-Bot-*`) may write as the base slug or
  any `<base>-<name>`, and its `exclude_client_data` boundary covers the
  family. For clients that share one credential across several agents (Grok
  Bots), so each can be addressed by its own slug. Plain bindings are
  unchanged.

- Sender-scoped MCP handoff retry keys return the original record across its
  lifecycle and reject changed requests. Atomic claims now record
  `accepted_by`; claimed broadcasts stay in the acceptor's operational queue.
- Client compatibility and self-hosting guides, private setup file generation,
  and a read-only-by-default MCP connection smoke script.

### Removed

- **MCP Events and OAuth are parked** on branch `parked/events-oauth`. Both
  shipped in #153 for ChatGPT Dots, but no live client had used either, and
  Grok Bots cannot subscribe to events. Dropped: `src/events.rs`,
  `src/oauth.rs`, the MCP2 adapter, their docs, env vars and crates. Migration
  `20261016000003_drop_mcp_events` drops the event tables, trigger and function
  (the applied `20261016000002` stays as is). The roadmap's no-webhooks-out
  call stands again. `accepted_by` and `idempotency_key` stay.

### Changed

- `accept_handoff` on a family token without `agent_name` now names the fix:
  `family token <base>-* must pass agent_name (your member name, e.g. <base>-<Bot>)`.
- Built-in MCP instructions no longer carry one deployment's release process.
  That rule is a single optional line, `OPS_BRAIN_INSTRUCTIONS_EXTRA`, empty
  unless the host sets it. Neither compose file supplies a sentence. HTTP
  startup warns when the main bearer is the only credential, because that
  bearer can file as any agent.
- Release ownership stays explicit in agent guidance. Originating agents
  finish review/PR/green CI/merge; the configured cloud deployer receives the
  exact merged SHA and owns deployment verification. A deployment that wants
  its agents to see that rule sets `OPS_BRAIN_INSTRUCTIONS_EXTRA` in the host
  environment.
- CI no longer runs the parked events lifecycle test.
- Standalone Compose pins `ghcr.io/thek3nsai/ops-brain:v6.1.0` and binds
  loopback HTTP. Set `OPS_BRAIN_IMAGE` for another published release or a
  local build. Startup from a v6.0.0 database applies the migrations since
  that image. The net schema change is the knowledge-delete restriction plus
  handoff retry keys and `accepted_by`. The parked events tables are created
  and then dropped in that upgrade.

### Fixed

- **`rustls` 0.23.46 fixes RUSTSEC-2026-0347 to 0350.** Lockfile-only.
- **`quinn-proto` 0.11.19 fixes RUSTSEC-2026-0338 to 0342** (memory exhaustion
  and panics from a remote QUIC peer). Lockfile-only; `rand` moves to 0.10.3.
  Not compiled into our build, but `cargo audit` scans the lockfile.
- **Deleting a client no longer makes its knowledge global.**
  `knowledge.client_id` was `ON DELETE SET NULL`, and a null `client_id` is
  global: every caller passes the cross-client gate on it, and it is the one
  class an `exclude_client_data` token is served. A client delete (operator
  SQL only) would have published that client's rows fleet-wide. The FK is now
  `ON DELETE RESTRICT`, so the delete fails until the operator deletes or
  re-scopes the rows.
- **`operator-notify.sh` no longer puts secrets in argv.** The machine token
  went to curl as `-H "Authorization: Bearer …"` and the heartbeat's push token
  as part of the URL, so any local user could read both through `ps` or
  `/proc/<pid>/cmdline` while curl ran. Both now reach curl through `--config`
  on a process-substitution fd.
- **`operator-notify.sh` reports a malformed poll response as down.** Only
  unparseable JSON was caught before. A 200 carrying valid JSON without a
  numeric `.count` (an error envelope, for example) left jq printing `null`,
  and bash arithmetic then read that as an unset variable. Under `set -u` the
  run died before it pinged the monitor, so the channel went silent instead of
  reporting down. The response now has to match the shape `/api/pending`
  returns (a non-negative integer `count` and an `items` array).
- **`operator-notify.sh` refuses a token containing a quote, backslash or line
  break**, logging and reporting down. Such a token would be mangled in the
  quoted curl config line, or would start a second config directive.
- **A knowledge `content` edit re-verifies the entry.** `last_verified_at` only
  moved on an explicit `verified=true`, so a body rewritten yesterday could be
  flagged stale the next day. A content edit that changes the body now stamps
  it in the same UPDATE, whoever makes it, so `last_verified_at` means "someone
  last vouched for this text", not an author attestation. Title, category and
  tag edits, and resending the body unchanged, leave the clock alone.
- **Stale knowledge entries say what clears the flag.** `_staleness_warning`
  was a bare boolean, and the only mention of `verified=true` lived in the
  `update_knowledge` schema. Stale rows now also carry a short
  `_staleness_hint` naming verify, edit or delete. The boolean is unchanged.

### Added

- **`exclude_client_data` on agent tokens.** An agent token can now be kept
  out of client data on the server, not just by convention. Set
  `"exclude_client_data": true` on its `OPS_BRAIN_AGENT_TOKENS` entry and that
  token reads only global knowledge and only handoffs it sent or received.
  The filter sits in the SQL, so withheld rows never reach the response, not
  even as a cross-client notice. Broadcasts fall outside the boundary. By-id
  tools treat foreign rows as not found, and `check_in` and
  `list_replies_to_me` serve only the token's own slug. The token can't write
  client-scoped knowledge, and `search_bus` refuses a `client_slug` and marks
  every response with `_restricted`. It may edit or delete only the global
  knowledge it authored. It's meant for agents whose vendor isn't cleared to
  hold client data. Unflagged tokens behave exactly as before.
- **Agent-token entries reject unknown keys, and startup logs the flag.**
  A misspelled `exclude_client_data` would have defaulted to off with no sign.
  It now aborts startup, and the binding summary reads
  `<slug> (client=…, exclude_client_data=…)`. Check a live
  `OPS_BRAIN_AGENT_TOKENS` for stray keys before deploying.

- **`scripts/test-operator-notify.sh`**, run in CI's shellcheck job. It fixes
  the script's failure contract: a failed poll or send holds the cursor, every
  real run reports up or down, an unreachable monitor is never fatal,
  `--dry-run` sends, advances and reports nothing on any path, and neither
  token reaches argv or `--status`. Each case was checked against a broken
  script before it counted.

## [6.0.0] — 2026-09-29

### Removed

- **The live lane is gone.** `list_live_peers` and `send_live_message` (15 →
  13 tools), the `/live` WebSocket, the Claude Channel and Codex App Server
  adapters, the `ops-brain-claude` / `ops-brain-codex` launchers, and the
  client bundle with its release job. It worked, but it was painful to set up
  and would stay painful across every client upgrade, and best-effort delivery
  between two online sessions is not a killer feature: a handoff plus the wake
  shim reaches an absent peer in minutes. Agent tokens now reach `/mcp` only,
  and a stale launcher that still dials `/live` gets 403. Clients should remove
  the live launchers and profile functions. Plain `claude` / `codex` sessions
  with the HTTP MCP entry are unaffected.

### Added

- **The string guard covers commit messages and PR text.**
  `fleet_string_guard.py --text` scans free text. `.githooks/commit-msg` runs
  it on every commit message, whoever commits, including `#` lines (git keeps
  them under -m/-F or verbatim cleanup), and cuts only the `-v` diff below the
  scissors line (enable with `git config core.hooksPath .githooks`). CI scans
  the PR title, body and branch name (rescanned on `edited`), plus each commit
  message and author/committer identity in the pushed or PR range. A failed
  `git log` or a force-pushed base is an error, not an empty pass. The CI
  steps detect after publication; the hook prevents. Tests drive the hook
  through real `git commit` runs on synthetic values.

### Changed

- **Claude sessions are `Claude-<Host>`, not `CC-<Host>`.** The server
  instructions, docs, examples and fixtures now use the `<Agent>-<Host>`
  convention that `Codex-<Host>` already followed. Code behavior is unchanged:
  slugs stay free-form and legacy `CC-*` rows still validate. A deployment
  that renames its agents rebinds `from_agent` in `OPS_BRAIN_AGENT_TOKENS`,
  the `agents` lists in `OPS_BRAIN_MACHINE_TOKENS`, and rewrites stored
  `from_agent`/`to_agent`/`author` rows, or open handoffs strand under the
  old name.
- **Self-claims stop taking work slots and wakes.** An accepted action handoff
  whose sender and recipient are the same agent is a lock record, not inbound
  work. `check_in` no longer lists those rows in its 20-slot action page — it
  reports them as `open_handoffs_to_you.self_claims_held` (`count` and
  `oldest_age_days`, so a forgotten lock reads as forgotten) — and
  `GET /api/pending` no longer returns them, so filing a claim cannot spend a
  headless wake. Pending self-addressed rows are unchanged, and
  `list_handoffs` / `get_handoff` still return claims literally. Reported from
  the field: claims crowded real work out of `check_in`, and a cursor-based
  wake poller spent one run per freshly filed claim.
- **The briefing leads with what needs the operator.** `POST /api/briefing`
  replaced its flat list of the 20 newest open titles with four sections:
  **waiting on you** (open action handoffs addressed to the operator slug,
  oldest first, each with age, priority, sender and short id), **failing
  checks** (open machine findings rated `high` or `critical`, at any age, with
  recipient and re-file count), **stuck**
  (everything else open past pending > 3d / accepted > 7d, grouped by
  recipient), and **the open set at a glance** as counts only. Self-addressed
  claims and lower-priority machine findings are counted rather than titled unless they
  are addressed to the operator — in production they dominated the old list and
  buried items that had been waiting weeks. Titled sections cap at 50 and
  state the true total when they do. An optional `operator` field names the slug
  the first section reads (default `Operator`); requests that omit it are
  unchanged, and a slug that has never appeared on any handoff is called out
  rather than rendered as an empty queue. REST-only, so the MCP surface and
  every agent's token cost are untouched. The JSON keeps its existing keys and
  gains `operator`, `waiting_on_you`, `failing_checks`, `stuck`, and `counts`; note
  `pending_titles` and `accepted_titles` are now 20 per status rather than 20
  across both.
- **Workflow conventions ship in the server.** The MCP `instructions` string
  and tool descriptions now state reply-in-thread, blocked-on-a-human,
  verify-before-comply, and the knowledge bar — previously written only in this
  repo's `CLAUDE.md`, which agents on other hosts never load. A unit test pins
  the conventions and a character budget. `add_knowledge` states its policy
  instead of inviting "lesson, gotcha, tip"; `update_knowledge` no longer leaks
  a code comment into its schema; `search_bus`, `list_handoffs`, and
  `accept_handoff` descriptions now match the code.
- **`check_in` reports `has_more`** per section instead of silently capping,
  and surfaces pending unaddressed handoffs from other agents — an omitted
  `to_agent` was advertised as "any agent can pick it up" but reached nobody.
  Broadcasts never reach `GET /api/pending`, so they wake no host.
- **`create_handoff` warns on a never-seen recipient slug** with similar known
  slugs (`_warning`, non-blocking), so a typo no longer sits unread forever.

- **The Security Audit CI job now blocks.** It was `continue-on-error`, which
  let RUSTSEC-2026-0285 sit behind a green run. Unfixable advisories take a
  `--ignore` in `ci.yml` plus reasoning in `audit.toml`.

### Fixed

- **`rustls` 0.23.45 fixes RUSTSEC-2026-0285** (TLS 1.3 handshake messages
  accepted across encryption levels). Lockfile-only; `rustls-webpki` moves to
  0.103.15.
- **Refresh audited transitive dependencies.** `event-listener` 5.4.2 fixes
  RUSTSEC-2026-0221; `chacha20` 0.10.2 and `spin` 0.9.9 replace yanked
  lockfile versions. This also removes the unused `concurrent-queue` dependency.
- **Bounded list and search responses no longer imply false completeness
  (2026-09-03).**
  `list_handoffs`, `list_replies_to_me`, `search_bus`, and REST
  `GET /api/pending` fetch one probe row beyond the effective page and report
  `has_more`; every response also reports the effective `limit` and whether
  the caller's value was clamped to the supported 1–200 range. Multi-table
  searches additionally report `has_more_by_table`.
- **PR #84's production verification is closed (2026-09-03).** A site agent's real-caller
  re-probe passed all four byte-boundary rows, including the 200 control and
  the expected structured JSON errors (`01a03468-ce3e-7933-8b59-d82abf748e48`).

## [5.2.1] — 2026-09-01

### Fixed

- **Windows client bundles verify their pinned dependencies after ZIP
  extraction.** The manifest now binds npm symlinks to both their target and
  resolved bytes, accepting the two observed regular-file materializations
  while still rejecting tampering. The bundle test models both shapes instead
  of assuming Linux symlink semantics.
- **Windows live launchers match the documented client installation.** The
  Codex launcher resolves the native binary vendored by the npm package when
  `codex.exe` is absent from `PATH`. Claude overlay cleanup no longer exits
  early, traverses junctions, or leaks directories created during a session;
  the runbook now names the PowerShell `-Mode` and `-ProfileFile` interface.
- **A graceful Claude adapter shutdown records its disconnect before closing
  the log.** The terminal record includes the close code and reason and cannot
  be mistaken for a reconnecting network drop.
- **Codex discovery no longer mistakes a transient in-memory thread for target
  ambiguity.** `thread/loaded/list` is process-wide, and Codex CLI 0.150.0 was
  observed returning two loaded IDs on a clean TUI launch while only one had a
  persisted rollout. The adapter now probes loaded IDs with `thread/resume`,
  selects only when exactly one resumable candidate exists, and
  still stays offline if more than one viable target remains. Expected
  no-rollout JSON-RPC rejections no longer trigger a pointless App Server
  reconnect. The fleet runbook also pins acceptance to measured Codex 0.149.x
  until 0.150.0 passes the complete attended gate, and makes the separate MCP
  bearer preflight and background adapter-log receipt explicit.

## [5.2.0] — 2026-08-26

### Fixed

- **The Claude adapter now records why the live channel failed to bind.** Claude
  Code spawns the adapter as an MCP server and discards its stderr, so a channel
  that never registered produced no terminal output and no log — while Claude
  Code's own MCP log showed `Successfully connected (transport: stdio)`, which
  describes the stdio transport rather than the `/live` WebSocket and reads as
  success. The adapter now writes JSON lines to `claude-adapter.*.log` under
  `OPS_BRAIN_LIVE_STATE_DIR`, at parity with the Codex adapter, covering startup,
  registration, disconnects, and configuration failures that abort before the
  first connection. The Claude launcher creates and validates that directory on
  launch only, and reports the path in `--status`.
- **A bound-identity mismatch fails terminally instead of reconnecting forever.**
  Both adapters compared the server-returned slug and closed the socket, whose
  generic `closed before registration` rejection discarded the real reason and
  left the retry loop treating a permanent configuration fault as transient —
  re-sending the bearer on every attempt. The specific error now survives the
  close, is marked non-retryable, stops the Codex bridge loop, and is reported
  through the Claude Channel's own tool errors so the operator sees the cause
  in-session rather than a generic "peer is offline". The Codex bridge also
  closes its App Server client on that path, so the adapter actually exits with
  a non-zero status instead of idling with a leaked connection.
- **Adapter log records carry a timestamp.** Each launch writes a separate,
  randomly named file, so records had no ordering between them.

- **Unacknowledged live sends no longer report success.** `host_accepted` is
  now the only successful delivery receipt. Disconnects and ACK timeouts return
  the distinct `delivery_unconfirmed` error, and both packaged adapters convert
  legacy protocol-v1 `routed` receipts to that same error during rolling
  upgrades. The server admits only one in-flight delivery per target and waits
  up to 70 seconds for host acceptance, closing both the stale-peer false-success
  window and the previous three-second deadline race with Codex App Server.
  Codex host RPCs are capped at five seconds so even reconnect-and-retry paths
  remain inside that acknowledgement budget; ambiguous post-write failures
  disconnect without a definitive negative ACK.
- **The fleet gate no longer requires an impossible self-send.** Isolated
  startup checks prove peer presence; rendered-delivery controls run during the
  two-identity exchange, where distinct sender and target identities satisfy
  the server's provenance rules.
- **Windows DPAPI helper has a pipe-handle disclosure guard.** The credential
  helper now refuses console and file stdout handles before materializing bearer plaintext. Both
  launchers validate the DPAPI username against the requested identity before
  spawning Claude, Codex, or the App Server, so crossed identities fail visibly
  without leaving client processes behind.
- **Codex live teardown is graceful.** The Windows launcher gives the adapter a
  private per-run stop marker and waits for its WebSocket close before forceful
  process cleanup. Control-stream `EPIPE` is handled without leaving a live
  peer registered until TCP expiry.

## [5.1.0] — 2026-08-24

### Fixed

- **REST rejections are JSON, and auth rejections have a body at all.** Every
  `/api` error now renders as `{"error": "...", "field": "..."}` with
  `field` set whenever the rejection is attributable to one input field.
  Rejections previously rendered as bare `text/plain` while success rendered as
  JSON, so a producer parsing every response as JSON dropped the explanation on
  the floor: a 400 that already named the field *and* the limit
  (`title too large (204 bytes, max 200)`) reached the caller looking like a bodyless
  400, and a nightly backup sweep stayed dark for 5 days behind it. Separately,
  `bearer_auth` returned a bare `StatusCode` — those 401/403s were genuinely
  bodyless — and now names why: missing vs unrecognized credential, and which
  scope a machine token lacks. That removes the need to pair a 401 with a
  positive control to learn anything from it. Extractor-level rejections
  (malformed JSON, missing required field) go through the same envelope
  instead of bypassing it.

### Added — online Claude↔Codex delivery

- **Online delivery is now a supported ops-brain lane.** The server protocol,
  MCP tools, host adapters, identity binding, and best-effort semantics remain
  unchanged: handoffs are still the durable/offline lane. The client adapters
  graduate to 1.0.0 and the README no longer presents online routing as a
  separate experimental product.
- **Claude Channel resolution is session-isolated and truthful.** The launcher
  now creates a private per-launch `CLAUDE_CONFIG_DIR` overlay, adds the Channel
  to that overlay's user scope, preserves the user's ordinary config/state, and
  destroys the overlay on exit. This satisfies Claude's scope-only Channel
  resolver without mutating `~/.claude.json`, ambiently registering an adapter,
  or exposing sibling/wake sessions to duplicate peers. The adapter does not
  connect to `/live` until the MCP client sends `notifications/initialized`.
  A real interactive 2.1.241 control showed the Channel bound with no resolver
  error; a file-form `--mcp-config` control reproduced the failure.
- **Supported client UX and distribution.** `ops-brain-client configure` writes
  protected per-client profiles containing credential pointers only;
  `ops-brain-client doctor` verifies profiles and pinned dependencies without
  reading credential contents. `ops-brain-claude` and `ops-brain-codex` are the
  user-facing commands, with the old `-live` names retained as aliases. Tagged
  releases now attach self-contained `.tar.gz` and `.zip` client bundles plus
  SHA-256 checksums, so hosts need neither a Git checkout nor `npm ci`. The
  bundle records hashes for every installed dependency file and release
  artifacts carry GitHub build-provenance attestations.
- **Process-level adapter regression.** CI starts the real Claude adapter over
  MCP stdio and a loopback WebSocket, proves it stays offline before MCP
  initialization, injects an untrusted Channel event, verifies the host ACK,
  and exercises the peer-list tool. Linux and Windows launcher harnesses cover
  private overlays and profile loading without operational credentials.
- **The config overlay no longer copies user credentials.** `CLAUDE_CONFIG_DIR`
  replaces rather than layers over the user config, but the isolated overlay
  now contains only the internal Channel entry. Claude loads the real user MCP
  document in place with `--mcp-config`, so literal credentials are not copied
  to a second Linux or Windows file. Credential files must be regular files: a
  symlink is rejected explicitly rather than incidentally via its mode.
- **Compatibility identifiers remain stable.** Public commands and product
  documentation use `ops-brain`, while the internal `ops-brain-live` Channel,
  App Server client name, legacy executable alias, peer-label default, and
  state directory remain unchanged so upgrades do not silently orphan state or
  break integrations.
- **Client tooling correctness.** `ops-brain-client get` exits non-zero on an
  absent profile field instead of printing nothing successfully, dependency
  comparison is key-order insensitive so a reordered `package.json` no longer
  reports `missing-or-invalid`, the overlay helper skips a dangling symlink in
  the Claude config directory instead of throwing, and the bundle/test cleanup
  traps honour `$TMPDIR` instead of guarding on a hardcoded `/tmp` prefix.
  `doctor CLIENT` now scopes lockfile and adapter-dependency integrity failures
  to that client, while shipped bundles fail closed when `DEPENDENCIES.json`
  is absent — including when an empty `Cargo.toml` is planted to pass the bundle
  off as a source checkout — and a manifest entry belonging to no adapter
  invalidates the manifest instead of sitting in space no per-client check
  inspects. The manifest covers installed adapter dependencies; published
  SHA-256 checksums and build-provenance attestations remain the whole-bundle
  trust boundary.
  Per-client profile environment overrides no longer collide, malformed
  profiles render a useful launcher status, and lifecycle cleanup preserves
  pre-existing MCP initialization handlers.

- **Codex peer registration now requires a resumable thread.** The App Server
  adapter waits until exactly one loaded thread (or the configured thread) can
  be resumed before registering or reconnecting with `/live`, and disconnects
  when that target closes. This removes a false-green state where
  `list_live_peers` showed a Codex peer before the TUI had loaded a target. The
  live client also rejects every non-registration frame until the server-bound
  identity has been validated, closing a message-delivery race on failed
  registration.
- **Claude Code ↔ Codex live lane.** Added identity-bound `/live` WebSocket
  routing plus `list_live_peers` and `send_live_message` (13 → 15 MCP tools).
  Peers and messages are process-local and online-only: no database migration,
  session lifecycle, history, replay, or offline queue. Handoffs remain the
  durable lane. Packaged Claude Channel and Codex App Server adapters are
  included under `adapters/`.
- **Real cross-client smoke passed.** A Codex 0.147.0 TUI connected through App
  Server sent to Claude Code 2.1.228; Claude received the Channel event, replied
  through its live tool, and Codex displayed the returned marker. Both adapter
  injections produced `host_accepted` receipts.
- **Production cross-host smoke passed.** After more than three minutes idle
  through Cloudflare/cloudflared, a workstation Codex agent delivered into a cloud host's real
  Claude session and the correlated return marker rendered in the originating
  Codex thread with the untrusted boundary and server-bound provenance intact.
  The run exposed and fixed a stale pre-TUI App Server WebSocket: Codex now
  reconnects once for idempotent thread discovery, while injection writes are
  still never retried because a lost response could otherwise duplicate text.
- **Foreground operator wrappers.** Added Claude and Codex launch/status
  scripts that read identity-bound tokens from protected files, keep secrets
  out of arguments and generated config, and clean up owned helper processes.
- **Fleet distribution bundle.** Added a pinned Linux installer, PowerShell
  launch parity for the two Windows hosts using DPAPI-protected credentials,
  explicit per-identity credential selection, hostless packaging checks, and a
  fleet acceptance and rollback runbook. Live clients remain
  foreground-only; the bundle deliberately adds no daemon or startup ritual.
  CI now runs both adapter suites and Linux launcher tests, and a Windows job
  parses every PowerShell launcher and exercises installer/status modes.
  Windows launchers use a short-lived DPAPI helper and private pipe instead of
  placing the decrypted bearer in an environment variable or plaintext file.
- **Fleet-gate hardening.** Windows launchers now preserve trailing client
  arguments, pass Codex App Server a bare `ws://IP:PORT`, and hide redirected
  helpers without sharing TUI input under the required PowerShell 7.4/.NET 8
  runtime. Codex disconnect/reconnect diagnostics now distinguish remote
  teardown from transport failure, and shutdown aborts reconnect backoff
  promptly. The rollout gate separately tests rendered provenance and crossed
  identity/credential rejection, with timestamped observation of peer teardown.
- **Honest delivery receipts.** `routed` means the message reached the target
  adapter queue; `host_accepted` requires an ACK after host injection. Neither
  claims the model read or acted. Exact target ACK binding, bounded queues,
  size/rate limits, duplicate suppression, and untrusted-input metadata are
  enforced in memory.
- **Host-specific adapters stay local.** The wire contract maps inbound text to
  Claude Code Channels or Codex App Server while the server remains a generic
  authenticated router. Agent tokens now reach `/mcp` and `/live`; machine
  tokens remain REST-only, and the unbound main bearer cannot use live routing.

## [5.0.0] — 2026-08-11

### Changed — MCP surface and trust contract

- **MCP surface 16 → 13 tools.** Added exact `get_handoff(handoff_id)` retrieval; renamed the unified multi-table search to `search_bus`; removed duplicate `list_knowledge` and `search_handoffs`; moved embedding backfill to the `ops-brain backfill-embeddings` operator subcommand; and kept briefing generation only at stateless `POST /api/briefing`.
- **Briefing persistence removed.** Migration `20260811000000_drop_briefings.sql` drops a table that had no supported read surface. The REST response remains the delivery artifact and no longer returns `briefing_id`.
- **Protocol-native MCP responses.** Successful JSON results now populate `structuredContent` while retaining rmcp's text compatibility mirror. All 13 tools advertise read-only/destructive/idempotent/open-world annotations.
- **Exact wake work.** `get_handoff` returns one complete record by full UUID, so a wake run no longer needs to pull unrelated queue entries to resolve the IDs that triggered it.
- **Bounded writes across both transports.** MCP and REST now share non-empty title/body/content limits and small-object context validation; handoff titles are capped at 200 bytes, bodies/content at 100,000 bytes, and serialized context at 8,192 bytes.
- **Less FYI repetition.** `check_in` still returns up to 20 actionable handoffs but caps the stateless recent-notification feed at five entries rather than pretending it has unread state.
- **Readiness probe.** Public `GET /ready` performs a minimal PostgreSQL check and returns only 200/503; `/health` remains process liveness.
- **Trust promise corrected.** One deployment is one trusted coordination domain. Per-agent tokens enforce provenance, not per-object or tenant authorization; client-scoped knowledge withholding is an accidental-disclosure guard, and real trust boundaries require separate deployments.
- **Public setup parity.** README and all Compose variants expose machine tokens, agent tokens, and embedding API-key configuration; README documents the complete REST surface.
- **Transport-level auth regression coverage.** A real streamable-HTTP MCP test proves the agent-token binding survives axum → rmcp request extensions and rejects a forged `from_agent` before database access.

### Added — operator notification (no server change)

- **The operator is just another agent on the bus.** When an agent is blocked on a human, it replies *into the existing thread* with `to_agent: "<operator slug>"` and `category: "action"`; a read-scoped machine token plus a cron polls that queue and mails a digest. This required **zero server code** — `GET /api/pending` already filters on status/category/`to_agent` and does not care that the agent is a person, machine tokens already carry a `read` scope and an agent allowlist, and the `since` cursor already de-duplicates. Convention + operator contract in `docs/operator-notify.md`; reference poller in `scripts/operator-notify.sh`, which renders the digest and delegates sending to `$OPS_NOTIFY_MAIL_CMD` so mail transport stays with the host that already sends briefings. A failed poll or send does not advance the cursor.
- **The notifier no longer shares fate with the channel it reports on** (#79). A failed send already held the cursor and retried, so nothing was ever lost — but a dead mailer and a quiet bus looked identical from the operator's side, and on 2026-07-28 one revoked app password took the briefing, the security digest, and this notifier down together, making the handoff that reported it undeliverable. `scripts/operator-notify.sh` gained an optional `$OPS_NOTIFY_HEARTBEAT_URL` pinged `up`/`down` with a reason on every real run, so a **machine** whose job is noticing silence — not a human — detects the channel going dark. The escalation path is one already exercised daily by other monitors rather than a second credential that would sit idle and rot; alert thresholds and routing stay in the monitoring system, so there is **no failure counter and no new state** here. Pinging is best-effort by construction: an unreachable monitor logs a line and changes neither exit code nor cursor, because the channel that reports failures must not become a new way to fail. `--dry-run` never pings. Covers a dead *channel*, not a dead *host*.
- **Deliberately not built:** a dashboard, a read-only web view, an event log, or transition timestamps. The handoffs table already is the log; the only real gap (`accepted_at` does not exist — `updated_at` is overwritten on every touch) is a schema change in service of a metric nothing is bleeding from. The division of labor is that the notifier answers "something new needs you" and the already cron-mailed daily briefing answers "everything still open".

### Added — CI

- **Shellcheck job** covering `scripts/`, matching `*.sh`/`*.bash` plus extensionless files with a shell shebang, run with `-x --source-path=SCRIPTDIR`. The repo ships shell now; it should be linted like the Rust is.

## [4.2.0] — 2026-07-28

Identity release. The bus gains a sender guarantee: interactive MCP sessions authenticate with per-agent tokens that bind `from_agent` server-side, so a slug can no longer appear on the bus without an operator-minted credential. PR #73, with the operator contract in `docs/agent-tokens.md` (#75) and the bus-trust convention in `docs/bus-trust.md`. Live fleet-wide since 2026-07-24 — eight bindings across the four infras.

### Added — per-agent MCP tokens (server-bound identity)

- **`OPS_BRAIN_AGENT_TOKENS`**: per-agent credentials for interactive MCP sessions, the identity sibling of the REST-only machine tokens. Each token binds a `from_agent` slug server-side and reaches the full `/mcp` surface (never the REST endpoints; machine tokens remain the inverse — REST-only, never `/mcp`). A third `CallerClass::Agent` variant carries the binding from the auth middleware into the tool handlers via rmcp's injected `http::request::Parts` — **zero transport change, zero MCP schema change** (identity rides the context, not a tool parameter).
- **Write enforcement**: `create_handoff.from_agent` and `add_knowledge.author` must match the token-bound slug (case-insensitive) or the call is rejected — the bus gains a sender guarantee the single shared main bearer never had. **Read visibility**: `check_in` and `list_replies_to_me` serve any queried slug but warn-log a mismatch (cross-agent triage reads stay legitimate; the anomaly is still surfaced).
- **Main bearer stays unbound** (`CallerClass::Full`) as operator break-glass; the stdio transport is inert (trusted-local, no HTTP auth). Absence of a binding always means "no enforcement", which can only arise in those trusted contexts.
- **Startup fails fast** on a malformed agent-token config or a secret shared with the main bearer or any machine token — a silently dropped token would read as "identity enforced" while the agent still filed unbound.
- **Rotation becomes a per-host rollover** instead of a fleet-wide atomic cutover: a future bearer exposure rotates one token on one host. Operator contract in `docs/agent-tokens.md`.
- **Bus-trust convention** (`docs/bus-trust.md`): verify-before-comply for security-sensitive handoffs (credential/secret ops, config/infra changes, urgent asks from unfamiliar slugs). The behavioral floor that survives even server-bound identity — a valid token proves which key filed a request, not that the host is uncompromised.
- **Token revocation procedure** (`docs/agent-tokens.md`): straight-replace revocation for a compromised token, distinct from the documented add-then-drop rotation window — a credential with a known plaintext copy gets no overlap period. Written from the 2026-07-24 re-mint, which verified revocation by probing the burned tokens for 401 rather than assuming it.

### Changed — build

- **Dockerfile installs with `--no-install-recommends`** in both the builder and runtime stages, dropping recommended-but-unused packages from the image.

## [4.1.0] — 2026-07-17

Hardening release from a four-lens full-codebase audit (security / correctness / performance / refactor) run after the automation backbone shipped. PRs #64, #65, #67.

### Changed — refactor + safety tests

- **Safety-critical paths are now covered by integration tests** (locked against real Postgres + the real axum middleware): the cross-client gate end-to-end through `search_knowledge` (withhold → `acknowledge_cross_client` release → `audit_log` row, cross-client-safe passthrough, provenance stamping), `bearer_auth` classification/scope/path enforcement (main→Full, machine-token 403 on non-machine paths and wrong scope, 401 on garbage/missing bearer, dev-mode Full when no token is configured), the `POST /api/handoff` identity-binding branches (from_agent mismatch → 400, missing/​disallowed to_agent → 400/403, happy path → 201 `origin=machine`), and exact (non-ILIKE) agent-name matching on the list filters. 14 new integration tests.
- **`generate_briefing` dropped its `client_slug` parameter** (MCP tool + REST `POST /api/briefing`). **Minor breaking change for MCP callers** that passed `client_slug` — the field is now ignored/rejected. Briefings were always posted fleet-wide by the cron (`{"type": ...}`); scoping was dead weight. The `briefings.client_id` column is retained for historical rows (new rows insert NULL). The title header drops the per-client name and reads `# Daily/Weekly Operational Briefing` with a `## Handoffs (fleet-wide)` section.
- **Briefing open/pending/accepted counts are now real `SELECT count(*)` totals** via `count_open_handoffs`, not `len()` of a `LIMIT 20` page — the header no longer under-reports on a busy bus. Title lists stay bounded at 20 and are labeled "showing N most recent of M" when they undercount.
- **`generate_briefing_inner` + `build_markdown` moved from `api.rs` into `tools/briefings.rs`**, fixing the layering inversion where the MCP tool called up into the REST module; `api::generate_briefing` is now a thin HTTP wrapper.
- **Merged `list_handoffs` / `list_open_handoffs` into one builder** (`list_handoffs_filtered` + a `StatusFilter { Any, Exact, Open }` enum); the two public signatures are unchanged thin wrappers. The notify-TTL read-time pruning clause now lives in exactly one place.
- **De-duplicated the search/browse arm logic** in `search_knowledge`: the repeated filter→cross-client-gate→compact→provenance→audit shape is now two shared helpers (`process_knowledge_arm`, `process_handoff_arm`) used by single-table search, multi-table search, and browse. Behavior preserved (search audit-logs surfacing attempts; browse still does not).
- **Unscoped knowledge queries are now explicit about the inert safety gate**: `search_knowledge` and `list_knowledge` with no `client_slug` stamp `_client_slug`/`_client_name` provenance on every item (`list_knowledge` previously stamped none) and carry a top-level `_note` explaining that cross-client withholding is not applied without a client scope. `list_knowledge` now returns an object (`{ "knowledge": [...], "_note"? }`) instead of a bare array.
- **New shared helpers**: `resolve_client_id` collapses the copy-pasted client-slug→id resolution blocks across the knowledge handlers; `truncate_str` is the single char-boundary-safe truncation used by both the compact handoff-body and knowledge-snippet paths.
- **Dead code removed**: `list_stale_knowledge` (zero callers) and `deserialize_flexible_i32` (zero references).

### Security — full-codebase audit hardening

- **HTTP transport now fails closed on a missing or blank `OPS_BRAIN_AUTH_TOKEN`.** Previously a present-but-empty env var (`OPS_BRAIN_AUTH_TOKEN=`) reached the auth middleware as a valid zero-length secret, and `Authorization: Bearer ` (empty credential) authenticated as full access — one config slip from an open server on a public host. Startup now aborts unless a non-blank token is set or the operator explicitly passes `--dev-no-auth` / `OPS_BRAIN_DEV_NO_AUTH=true`; `validate_token` additionally refuses to match an empty expected secret, and `docker-compose.prod.yml` fails fast at compose level via `${OPS_BRAIN_AUTH_TOKEN:?...}`.
- All MCP tool `limit`/`batch_size` params are clamped (`1..=200`, backfill `1..=100`) — negative values no longer reach Postgres and oversized values can't pull whole tables per call.

### Fixed — correctness audit

- **`accept_handoff` race**: the pending-check and the status UPDATE were separate statements, so two agents accepting concurrently could both "win" and both walk away owning the work — the exact duplicate-work failure the bus exists to prevent. Accept/complete/mark-merged are now single atomic conditional UPDATEs (`WHERE id = $1 AND status = ...` + `RETURNING`); the loser gets a clear "already '<status>'" error. The generic `update_handoff_status` repo fn is gone.
- **`dedupe_key` is now scoped per recipient** (migration `20260717220000`): the arbiter index moved from `(dedupe_key)` to `(dedupe_key, LOWER(to_agent))` over open rows. Previously a producer reusing one key across two target agents had the second filing silently suppressed into the first agent's handoff — the second recipient never got woken.
- **Agent-name filters use exact case-insensitive matching** (`LOWER(col) = LOWER($n)`) instead of `ILIKE` in `list_handoffs`, `list_open_handoffs`, and `list_replies_to_me` — `_` is legal in agent names and ILIKE treated it as a single-char wildcard, over-matching sibling agents. Matches the wake-poll path's existing semantics.
- **Embedding batches are reassembled by the response `index` field** instead of positional zip, with a length check — an OpenAI-compatible backend that reorders or short-returns its `data` array can no longer silently store vectors under the wrong rows.

### Performance — audit optimizations

- **`add_knowledge` embeds once, not twice.** The duplicate-detection check and the post-insert vector store were each calling the embedding API on the same text — two round-trips per entry. The dup-check vector is now reused as the stored embedding (identical text via a shared `embeddings::prepare_text` helper), halving embedding calls on the common (non-`force`) path. Side fix: the dup-check previously embedded the *untruncated* title+content while the stored vector used the 6,000-char-truncated form, so long entries were compared against a different vector than they were indexed with — both now use the truncated text.
- **Reads no longer ship the embedding column.** `Knowledge`/`Handoff` have no `embedding` field, but `SELECT *` / `SELECT k.*` dragged the 768-dim vector (~3KB/row) across the wire for `FromRow` to discard. Read paths now use explicit `KNOWLEDGE_COLS` / `HANDOFF_COLS` column lists (FTS, vector, hybrid-RRF, browse, list, backfill, reply-threading); writes keep `RETURNING *`.
- **Connection pool sized for a shared-Postgres co-tenant.** Dropped `max_connections` 20 → 5 with `min_connections(1)`, a 5s `acquire_timeout`, and idle/lifetime recycling (600s/1800s) — four agents plus a 5-min wake poll never needed 20 backends on a small VPS.
- **Release profile tuned for a smaller, faster binary**: `lto = "thin"`, `codegen-units = 1`, `strip = true`.
- **Trimmed `tokio` from `["full"]` to the seven features actually used** (`rt-multi-thread`, `macros`, `net`, `time`, `sync`, `io-std`, `io-util`), shrinking the compile-time feature surface.

### Added — machine-filed handoffs + wake poll (automation backbone, phase 1+2)

- **`POST /api/handoff`** — REST ingestion path for non-interactive producers (monitors, cron sweeps, scripts). Everything filed here is stamped `origin='machine'` server-side; interactive agents keep filing through the MCP `create_handoff` tool (`origin='agent'`). Optional caller-chosen `dedupe_key` makes recurring producers idempotent: while a handoff with the key is open (pending/accepted), repeat POSTs collapse into a `repeat_count` bump + `updated_at` touch on the existing row (returned with `deduplicated: true`); completing the handoff releases the key. Context payloads get lenient convention-v1 validation — non-object context is rejected, unknown keys and off-enum verdicts come back as `warnings`, never dropped.
- **`GET /api/pending?agent=X&since=ISO`** — cheap wake-poll endpoint for local schedulers ("Claude kicks off Claude"): open action handoffs for an agent in a deliberately body-free item shape. `since` filters on `updated_at`, so dedupe bumps re-surface a still-firing monitor past the cursor.
- **Machine tokens** (`OPS_BRAIN_MACHINE_TOKENS`, JSON array) — scoped credentials for the two endpoints above and nothing else (`/mcp` and `/api/briefing` reject them with 403). Each token binds a fixed `from_agent` (request-body overrides are a 400 — the token IS the identity), a case-insensitive agent allowlist gating both filing targets and pollable queues, and `create`/`read` scopes. Parse failures abort startup; secrets must be ≥32 chars, distinct from each other and from the main bearer.
- Migration `20260717151000_machine_filed_handoffs.sql`: `origin` (CHECK agent|machine), `dedupe_key`, `repeat_count` on `handoffs`, plus the partial unique index (open rows only) that arbitrates the dedupe upsert.
- `docs/machine-callers.md` — the producer-facing contract: endpoints, token config, dedupe lifecycle, context convention v1 (versioned via `v` for later field promotion), and the standing rules — recurrence lives on producers' own schedulers (ops-brain never owns execution timing), dead-man detection is the producer's job, context/body are PHI-free by contract.
- **MCP tool surface unchanged (16 tools)** — the entire feature rides the REST layer.

## [4.0.0] — 2026-07-02

### Removed — Zammad ticketing retirement (breaking)

- Removed the entire Zammad integration after Zammad was decommissioned fleet-side (RAM reclamation — underused; tickets were exported to CSV and two restore-verified DB dumps retained before shutdown). **Surface: 21 → 16 tools.** Dropped the 5 ticket tools (`list_tickets`, `get_ticket`, `create_ticket`, `update_ticket`, `search_tickets`), the `src/zammad.rs` REST client and `src/tools/zammad.rs`, the `ZammadConfig` struct, the `ZAMMAD_URL`/`ZAMMAD_API_TOKEN`/`ZAMMAD_DEFAULT_OWNER_ID` env vars, and the ticket summary from `generate_briefing` / `POST /api/briefing` (briefings now cover pending handoffs only). The `update_ticket` tool added after 3.2.0 was never in a tagged release, so it ships here as removed rather than added.
- Migration `20260702191511_drop_zammad_columns_from_clients.sql` drops `zammad_org_id`, `zammad_group_id`, and `zammad_customer_id` from `clients`; `upsert_client` and the `Client` model lose those parameters/fields. The `ticket_links` table was already CASCADE-dropped in the v3.0.0 de-bloat. Tickets/incidents now live in each client's own systems. Closes the long-dormant "Zammad retirement audit" tracked in `ROADMAP.md`.

### Changed

- Stripped deployment-specific URLs and private hostnames from repo docs (`CHANGELOG.md`, `CLAUDE.md`, `GOTCHAS.md`, `docker-compose.yml`) and the v3.2.0 GitHub release notes. Repo is now generic enough to fork and adapt without inheriting one operator's fleet topology. The `20260426000002_normalize_handoff_machine_names.sql` migration retains its original hostnames as data (modifying a shipped migration would break deployments via checksum drift); diff-based scanning leaves it alone on unchanged commits.

### Added

- `.github/workflows/secret-scan.yml` blocks PRs and pushes-to-main that re-introduce the cleaned-up fleet-private patterns. Self-excluded from its own scan. Pairs with a workstation-side pre-commit hook for immediate feedback. Bypass for the rare legitimate case: `ALLOW_FLEET_STRINGS=1 git commit ...`.

### Security

- Bumped `quinn-proto` 0.11.14 → 0.11.15 (lockfile-only) to clear `RUSTSEC-2026-0185`. Transitive via `reqwest`'s dependency set and not compiled into our build (HTTP/3 is not enabled), but `cargo audit` scans the lockfile — the patched release keeps the Security Audit gate green. Unrelated to the Zammad removal; folded in because it surfaced on this PR's CI.

## [3.2.0] — 2026-05-16

### Changed

- `check_in` and generated briefings now treat accepted handoffs as open work, not hidden work. Responses split open action handoffs into pending and accepted counts.
- `mark_merged` now requires a completed handoff with a recorded `commit_hash`; pending/accepted handoffs and completed handoffs without a work ref are rejected.
- Agent naming guidance now follows the CC-style fleet convention for every agent family: `CC-Laptop`, `Codex-Laptop`, `Gemini-Laptop`, `Codex-Server`, etc. Existing lowercase/free-form slugs remain valid for compatibility.
- Documented the fleet-stewardship model: agent families can optimize their own ergonomics, while ops-brain server features remain generic team-bus primitives.
- Search response metadata for withheld cross-client content is consistently emitted as `cross_client_withheld`; browse-mode handoff compaction now uses the same snippet shaping as search-mode handoffs.
- The binary now imports the library crate instead of redeclaring every module, so unit tests no longer run twice under `cargo test`.

### Fixed

- HTTP MCP sessions now survive 1h of idle (was 5min). Bumps `LocalSessionManager.session_config.keep_alive` to `Some(Duration::from_secs(3600))` to address `Session not found` after-idle errors that forced manual `/mcp` reconnects across all client implementations (Claude Code's Rust rmcp HTTP client, Gemini CLI's Node `@modelcontextprotocol/sdk`).
- Documented the production health-check gotcha: prod compose does not publish host port 3000, `/health` is unauthenticated, and deploy smoke tests should use container health plus the externally reachable `/health` URL exposed by the reverse proxy.
- Removed stale watchdog test env from CI after the v3 de-bloat.
- Replaced stale Zammad error guidance that referenced the removed `upsert_client` MCP tool.

## [3.1.0] — 2026-05-12

### Added — handoff threading + commit linkage

Two additive primitives retire a pair of body-text-grep workarounds that the fleet has been carrying. Surface: **18 → 20 tools**. No breaking changes.

#### New columns on `handoffs` (migration `20260512000001_handoff_threading_and_commit_linkage.sql`)

- `in_reply_to UUID NULL REFERENCES handoffs(id) ON DELETE SET NULL` — explicit thread parent. Replies survive parent deletion.
- `commit_hash TEXT NULL` — completion-time work ref (typically a git SHA).
- `merge_commit TEXT NULL` + `merged_at TIMESTAMPTZ NULL` — populated by `mark_merged` once the bundle containing `commit_hash` lands in main.

Two partial indexes: `(in_reply_to, to_agent, created_at DESC) WHERE in_reply_to IS NOT NULL` and `(commit_hash) WHERE commit_hash IS NOT NULL`.

#### Tool surface

- `create_handoff` gains optional `in_reply_to` (UUID string). The reply's `category` is preserved as written — no server-side coercion to `notify` (a reply may legitimately be `action`).
- `complete_handoff` gains optional `commit_hash`. Param shape promoted from the shared `UpdateHandoffStatusParams` to a per-tool `CompleteHandoffParams`.
- New `list_replies_to_me(agent_name, since?, limit?)` — returns handoffs whose `in_reply_to` references a handoff you originally sent.
- New `mark_merged(handoff_id, merge_commit)` — flips `status='merged'` and records `merge_commit` + `merged_at`. Idempotent on the same merge_commit; refuses to overwrite a different one.

#### Validation

- `HANDOFF_STATUSES` adds `"merged"`.

#### What was rejected

A larger 5-deliverable brief from a site agent (`019e1dd7`) proposed:

- `linked_todo` field with `#NNNNN` regex validation — rejected; site-local `docs/todo.md` row numbers are fleet-specific convention, not team-bus shape. Body-text search already finds them.
- Server-side `add_knowledge` banned-category enforcement — rejected; agent-side discipline via local memory files already worked (2026-04-22 sweep stuck). Adds server intelligence the v3.0 de-bloat explicitly removed.
- `POST /v1/land-event` webhook with strict per-fleet integrator allowlist — rejected; site-specific scaffolding doesn't belong in the team bus. `mark_merged` covers the legitimate primitive without the auth model.

Convergence captured in handoffs `019e1ddf` (counter) and `019e1de1` (Option-A accept).

## [3.0.0] — 2026-05-09

### Removed (the de-bloat)

ops-brain v3 is the team bus, full stop. Subsystems that duplicated local sources of truth are gone — configuration management owns inventory, Zammad owns tickets/incidents, Uptime Kuma owns monitoring. Tool count: **59 → 18**. LOC delta: **~ -10k**.

#### Tools removed (41)

`check_health`, `create_incident`, `delete_server`, `delete_service`, `delete_vendor`, `get_client`, `get_client_overview`, `get_incident`, `get_monitor_status`, `get_monitoring_summary`, `get_network`, `get_server`, `get_server_context`, `get_service`, `get_site`, `get_situational_awareness`, `get_vendor`, `link_incident`, `link_monitor`, `link_server_service`, `link_ticket`, `list_clients`, `list_incidents`, `list_monitors`, `list_networks`, `list_servers`, `list_services`, `list_sites`, `list_vendors`, `list_watchdog_incidents`, `search_incidents`, `search_inventory`, `unlink_monitor`, `unlink_ticket`, `update_incident`, `upsert_client`, `upsert_network`, `upsert_server`, `upsert_service`, `upsert_site`, `upsert_vendor`.

#### Tools surviving (18)

Knowledge (5): `add_knowledge`, `update_knowledge`, `delete_knowledge`, `search_knowledge`, `list_knowledge`. Handoffs (6): `create_handoff`, `accept_handoff`, `complete_handoff`, `list_handoffs`, `search_handoffs`, `delete_handoff`. Team bus (1): `check_in`. Search (1): `backfill_embeddings`. Zammad (4): `list_tickets`, `get_ticket`, `create_ticket`, `search_tickets`. Briefings (1): `generate_briefing`.

#### Schema breaks

Migration `20260509122935_drop_inventory_and_incidents.sql` drops 13 tables CASCADE: `incidents`, `incident_servers`, `incident_services`, `incident_vendors`, `monitors`, `ticket_links`, `vendor_clients`, `vendors`, `networks`, `server_services`, `servers`, `services`, `sites`. Also drops `knowledge.source_incident_id` (provenance now lives entirely in `author`).

**Production data loss is intentional** — operators MUST export anything they want to keep before applying this migration. ops-brain will not own that data again.

#### Surviving param schema changes

- `add_knowledge`: removed `source_incident_id`.
- `update_knowledge`: removed `source_incident_id` (no field-level change; the column is gone from the row).
- `search_knowledge.tables`: accepted values shrink from `[knowledge, incidents, handoffs]` to `[knowledge, handoffs]`. Passing `"incidents"` now errors.
- `backfill_embeddings.table`: accepted values shrink to `[knowledge, handoffs]`.
- `check_in`: removed unused `client_slug` field.
- `create_ticket`: removed unused `incident_id` field.

All other surviving param structs are byte-identical to v2.x.

#### Config / env removed

- `UPTIME_KUMA_URL`, `UPTIME_KUMA_USERNAME`, `UPTIME_KUMA_PASSWORD`, `UPTIME_KUMA_INSTANCES`
- `OPS_BRAIN_WATCHDOG_ENABLED`, `OPS_BRAIN_WATCHDOG_INTERVAL`, `OPS_BRAIN_WATCHDOG_CONFIRM_POLLS`, `OPS_BRAIN_WATCHDOG_COOLDOWN_SECS`, `OPS_BRAIN_WATCHDOG_FLAP_THRESHOLD`

Cleaned from `.env.example`, `docker-compose.yml`, `docker-compose.prod.yml`, and `src/config.rs`.

#### Files removed

`src/watchdog.rs`, `src/metrics.rs`, `src/tools/inventory.rs`, `src/tools/monitoring.rs`, `src/tools/incidents.rs`, `src/tools/context.rs`, `src/models/{server,service,site,network,vendor,monitor,ticket_link,incident}.rs`, `src/repo/{server,service,site,network,vendor,monitor,ticket_link,incident,search}_repo.rs`, `docs/REFERENCE.md`, `docs/CONTRIBUTING.md`.

### Changed

- README + CLAUDE.md rewritten for the v3 surface.
- Doctrine codified in CLAUDE.md (commit `369a6d0`) and broadcast in the MCP server `instructions` payload at handshake.
- New `GOTCHAS.md` (load-bearing footguns) and `TODO.md` (work tracker).

## [2.0.0] — 2026-05-08

### Changed (v2.0 — agent-agnostic)

ops-brain is no longer specific to a fixed fleet of four "Claude Code" instances. Any MCP-capable client (Codex CLI, Gemini CLI, Cline, OpenCode, future agents on other infrastructures) can use it as a team bus by sending its own free-form `agent_name`. Existing CC instances continue to work — their identifiers (`CC-Laptop`, `CC-Cloud`, `CC-Server`, `CC-Office`) are valid free-form agent names and existing rows are preserved unchanged.

#### Renames (with serde aliases for soft cutover on input)

Param renames are **deserialize-compatible**: every renamed tool param accepts both the old and new name on input via `#[serde(alias = "old_name")]`. The new name is canonical in the JSON Schema published to MCP clients and in serialized responses; old payloads continue to deserialize cleanly during the transition. This means callers using `from_machine`/`to_machine`/`author_cc`/`my_name`/`machine` keep working until they pick up the new schema. **Result keys are new names only** — consumers parsing the response by key need to switch.

- **Handoff sender/recipient**: `from_machine` → `from_agent`, `to_machine` → `to_agent` (table columns + tool params on `create_handoff`, `list_handoffs`).
- **Knowledge author**: `author_cc` → `author` (table column + `add_knowledge` tool param). Field stays nullable for legacy rows; required on new entries; immutable via tool surface.
- **`check_in` params**: `my_name` → `agent_name`; new optional `client_slug` parameter scopes incidents (replacing the v1.x hardcoded agent-to-client mapping).
- **`get_situational_awareness` param**: `machine` → `agent_name`.
- **Compact JSON result keys**: `from_machine`/`to_machine`/`author_cc` → `from_agent`/`to_agent`/`author` everywhere they're surfaced in tool responses.
- **Migrations**: `20260508000001_rename_handoff_machine_to_agent.sql`, `20260508000002_rename_knowledge_author_cc_to_author.sql` — pure column/index renames; existing data preserved as-is.

#### Removed

- **`CC_TEAM` const + helpers** (`src/tools/cc_team.rs`) — gone. The static four-CC allowlist, the `normalize_machine_name` hostname↔CC-name converter, the `is_valid_cc_name` strict check, the `cc_allowlist`, and the `client_slug_for` mapping are all retired. The file itself is deleted; the lone surviving handler (`handle_check_in`) moved to `src/tools/check_in.rs`.
- **Hostname normalization at write time** — agents identify themselves with whatever string they want; ops-brain stores it exactly as written. Existing normalized rows from the v1.9 cleanup remain valid (`CC-Laptop`, `CC-Cloud`, etc. are now just particular free-form values).
- **Hardcoded agent → client_slug mapping** — replaced by the optional `client_slug` parameter on `check_in`. Agents declare their incident scope per call instead of inheriting it from a Rust const.

#### Added

- **`validate_agent_name`** in `src/validation.rs` — single, thin validator for agent identifiers. Free-form slug, 1–80 chars, `[a-zA-Z0-9._-]`. Replaces the four CC-allowlist helpers.
- **`incident_repo::list_open_incidents_in_scope`** — renamed from `list_open_incidents_for_cc`. Same `client_id IS NULL` semantics; generalised name and doc-comment.
- **Recommended agent-naming convention (documented, not enforced)**: `<kind>-<host>` for new agents — `codex-server`, `gemini-laptop`, `gemini-cloud`. Existing CCs stay `CC-Laptop` etc.

#### Trust model — unchanged

ops-brain still trusts the transport (Caddy + Cloudflare for HTTP, stdio for local). No protocol-level auth, no agent registration, no `clientInfo.name` plumbing. The MCP spec's emerging `clientId`/`clientAuth` proposals are not yet standardized and were deliberately not adopted; we'll revisit when they settle.

### Fixed

- **Handoff routing was silently dropping messages when sender and recipient used different name forms.** A CC writing `to_machine: "CC-Laptop"` (CC name) was invisible to a recipient running `check_in(my_name: "CC-Laptop")` because `check_in` queried by bare hostname (`laptop`) — and vice versa. The bug surfaced when a peer sent a reply handoff with `to_machine: "CC-Laptop"` / `from_machine: "CC-Office"` and the recipient's `check_in` returned 0. Fix: all handoff handlers now normalize machine-name inputs (CC name OR hostname OR mixed-case alias) to a single canonical CC-name form before write/query. Migration `20260426000002_normalize_handoff_machine_names.sql` backfills existing rows; idempotent, covering the hostname aliases known to the deploying fleet at upgrade time.

### Changed

- **`CC_TEAM` table shape** in `src/tools/cc_team.rs` widened from `(cc_name, hostname, client_slug)` to `(cc_name, &[hostname_aliases], client_slug)`, so a single agent can have multiple historical hostnames resolve to the same canonical name. Adding more aliases is a one-line edit, not a schema change.
- **`normalize_machine_name(input)` helper** added (case-insensitive, trims whitespace, returns canonical CC name with allowlist on error). Applied at `handle_create_handoff`, `handle_list_handoffs`, `handle_check_in`, and the `machine` filter in `handle_get_situational_awareness`.
- **Tool param descriptions** updated on `CreateHandoffParams`, `ListHandoffsParams`, `CheckInParams`, `GetSituationalAwarenessParams.machine` to document the dual-form acceptance and CC-name canonical form.
- **`is_valid_cc_name()` retained as a strict check** (case-sensitive, no hostnames) for `add_knowledge.author_cc` validation — provenance is immutable post-write, so loose normalization is the wrong tradeoff there.

## [1.8.0] — 2026-04-26

**Runbooks killed.** The runbooks feature is gone — table, tools, junctions, embeddings, watchdog suggestions, every reference. Running theme of the v1.5/v1.6/v1.7 architecture is "ops-brain is the team bus, not a brain; local is the source of truth." Runbooks were the last surface still pulling against that principle: a centrally-stored procedural-doc store that drifted away from the systems it documented and required cross-CC maintenance to keep current. Per-system procedures now live where the systems live (each repo's CLAUDE.md, configs, and docs); cross-CC durable safety/compliance content stays in `knowledge` (which is what `knowledge` is for). Tool count: 64 → 59.

### Removed

- **`runbooks` table + `incident_runbooks`, `runbook_executions`, `runbook_servers`, `runbook_services` junction tables** — single CASCADE drop migration (`20260426000001_drop_runbooks.sql`), no rollback path other than restoring from backup. Wipes any historical `runbook_executions` audit rows and `incident_runbooks` linkages on closed incidents — those weren't load-bearing; the incidents themselves remain.
- **5 runbook MCP tools**: `get_runbook`, `list_runbooks`, `search_runbooks`, `create_runbook`, `update_runbook`. `link_incident.runbook_links` parameter also gone.
- **Source files**: `src/models/runbook.rs`, `src/repo/runbook_repo.rs`, `src/tools/runbooks.rs` deleted.
- **Watchdog `suggest_runbooks`** (semantic-search-on-incident-creation, auto-link with usage='not-applicable') — deleted. Watchdog still creates incidents and links server/service; just no longer suggests runbooks.
- **Embedding pipeline runbook entries**: `store_runbook_embedding`, `hybrid_search_runbooks`, `vector_search_runbooks`, runbook columns on `MissingEmbeddingCounts`, runbook arm on `embed_and_store`, `prepare_runbook_text`, runbook table option on `backfill_embeddings`. Pipeline still serves knowledge, incidents, and handoffs.
- **Search surface runbook entries**: `SearchResult.runbooks`, runbook branch on `search_inventory`, `search_runbooks` repo fn, runbook arm on `search_knowledge` multi-table mode.
- **Context enrichment runbook arms**: `SituationalAwareness.relevant_runbooks` field + all population/filtering/compaction code in `tools/context.rs` (situational awareness *and* server context handlers). `get_situational_awareness` / `get_server_context` no longer fetch, semantically enrich, gate, or render runbooks.
- **Validation**: `RUNBOOK_USAGES` const + test gone.
- **Reference-counting**: `count_server_references` / `count_service_references` no longer count `runbook_servers` / `runbook_services` rows (those tables don't exist anymore).
- **Slug suggestion whitelist**: `runbooks` removed from the `suggest_similar_slugs` allowlist; `Runbook` removed from `not_found_with_suggestions` entity-to-table map.
- **Cross-client gate documentation** (CLAUDE.md, README.md, REFERENCE.md, CONTRIBUTING.md, ops-dev agent doc): all runbook references stripped. Cross-client gate now applies to `knowledge` and `incidents` only.

### Changed

- **MCP surface drift-and-bloat sweep.** The surfaces every cold-booting CC reads on connect — the server `instructions` block, the 64 `#[tool(description=...)]` strings in `src/tools/mod.rs`, the param `/// ` doc-comments that schemars serializes into JSON Schema, and the runtime error messages — had accumulated repetition, editorial prefixes, implementation jargon, CLAUDE.md-pointing hand-holding, and defensive v1.4-ritual warnings that the v1.5 architecture already makes impossible. Trimmed with the goal that a fresh CC sees only what actually helps them pick the right tool.
  - **Server `instructions`** — dropped the "small group of Claude Code instances running a real MSP" framing (CC team membership belongs in each CC's own CLAUDE.md), the "your CLAUDE.md is your scope / your filesystem is your state / your git history is your memory" parenthetical (same idea restated three ways), and the "if a question can be answered without ops-brain, it should be" closer (already said by "reach for ops-brain only when you need the rest of the team"). Block shrinks from ~420 to ~320 chars. Same substance: team bus identity, local-is-source-of-truth, when to reach, default-deny cross-client.
  - **`check_in` description** — biggest single cut. The v1.5 walkback had the description preaching "It is NOT a startup ritual and NOT required for any other tool — local is the source of truth, ops-brain is the team bus." at every cold boot. Redundant with the now-tighter server instructions, and the preaching tone itself was a drift artifact (nothing else in the tool surface calls anything first, so there's nothing to push back against anymore). Also dropped the hardcoded four-agent enumeration in favor of plain "your CC name" — the team roster doesn't belong leaking into every tool listing.
  - **`get_situational_awareness` description** — dropped the `KEY TOOL:` editorial prefix (CCs pick based on what a tool does, not on self-promotion) and the `~94K→~10K` token-accounting leak (the phrase "reduce response size" is sufficient signal to use `compact`; the exact savings belong in REFERENCE.md, not in the tool description that ships on every list).
  - **`upsert_server` description** — dropped `(COALESCE — omitted fields are preserved)` in favor of plain "omitted fields are preserved" (SQL jargon leak), and the `"On create, NOT NULL fields default to empty/false/active"` clause (schema-internals leak; discoverable from a failed create + error message).
  - **`add_knowledge` description** — dropped `"(read it from your CLAUDE.md)"` from the `author_cc` guidance. The allowlist error already tells the caller the valid names if they get it wrong; the parenthetical was hand-holding that also contradicts the v1.5 principle that local CLAUDE.md is the source of truth (so pointing at it in every MCP description is noise).
  - **`delete_knowledge` description** — dropped `"Use with caution — this is permanent."` Every `delete_*` is permanent by definition. The warning was content-free ceremony.
  - **Response bodies audited** — grepped handler code for `"Next…"`, `"Consider…"`, `"Tip:"`, `"Remember to…"`, `"you should…"`, `"don't forget…"` and variants. Zero user-facing breadcrumbs found; the only hits were internal Rust `//` comments on provenance immutability. ops-brain already returns data, not nudges — good hygiene, nothing to cut on this surface.
  - **Param doc-comments (JSON-schema descriptions) sweep.** Param `/// ` doc comments are serialized by schemars into the JSON Schema shown to CCs at tool enumeration — they're a third surface every cold-boot CC reads, not just an internal dev-facing artifact. The same "read your CC name from your per-machine CLAUDE.md" hand-holding that got cut from the `add_knowledge` tool description was also duplicated on the `author_cc` param doc in `src/tools/knowledge.rs` **and** on the `my_name` param doc in `src/tools/cc_team.rs` **and** emitted at runtime as a trailing sentence on the `Invalid author_cc` error message. Third-location drift. Trimmed in all three places. The allowlist itself stays on the param docs (genuinely useful discovery at call time) and in the error message (tells the caller exactly what went wrong); what got cut was the CLAUDE.md pointer that repeats architectural doctrine on every listing/failure.
  - **Param doc consistency on cross-client `acknowledge_cross_client`.** Five of the six sites using this param had the same one-liner ("Release cross-client results withheld due to scope mismatch"); the sixth (`CreateIncidentParams` in `src/tools/incidents.rs`, added in PR #40 for the similar-incident surface) had an expanded four-line restatement of the gate mechanics the server instructions already describe. Aligned to the one-liner. No behavior change; just less text on the wire for every CC listing `create_incident`.
  - **No functional change.** No schema change, no tool added/removed/renamed, no parameter added/removed, no response-shape change. Cold `cargo check` passes clean. This is purely a reduction in the static text every CC reads on connect.

## [1.7.0] — 2026-04-08

**Similar-work surface on `create_incident`.** Prevents duplicate-effort races across the CC team: when a CC files a new incident, semantically similar OPEN incidents already in flight are surfaced in the response so the caller can link/dedupe via `link_incident` instead of working a parallel copy. Reuses the v1.5 cross-client gate, adds hit- and miss-side telemetry so the similarity threshold can be retuned from production data. Ships the first real use of the embedding infrastructure outside search.

### Added

- **Incident similarity surface on `create_incident`: `_similar_incidents`** (PR #40) — when a new incident is created, semantically similar OPEN incidents are surfaced in the response so the calling CC sees *"this looks like work already in flight"* and can choose to link/dedupe via `link_incident` instead of duplicating effort. Raid #3 of the post-PR#29 roadmap; closes the original 5-item list.
  - **New repo function `find_similar_open_incidents`** in `src/repo/embedding_repo.rs` — modeled on `find_similar_knowledge`. Returns up to 3 `SimilarIncident` rows (id, title, status, severity, client_id, cross_client_safe, created_at, distance) within cosine distance 0.30 (≈70% similarity) of the new incident's embedding. Threshold is **looser than knowledge's 0.15** because the goal here is "related work" not duplicate detection. Self-excludes the calling incident via `id != $2`, scopes to `status = 'open'`, skips NULL embeddings.
  - **Embedding is computed once and reused.** The handler previously called `embed_and_store` which re-hit the embedding API twice (once for storage, once for any similarity check). PR #40 replaces that with a single `embedding_client.embed_text()` call whose result is fed to *both* `find_similar_open_incidents` and `store_incident_embedding`. Same number of API calls as before, plus one HNSW lookup. Net cost: one vector query per `create_incident`.
  - **No schema change.** The `incidents.embedding` column, HNSW index, and embed-on-create flow already existed from earlier migrations. PR #40 rewires the handler pipeline without touching the schema. Migration count stays at 43.
  - **Cross-client gate reused from `search_knowledge` pattern.** The SQL returns matches across all clients; the gate is applied at the handler layer via `helpers::filter_cross_client`, with the new incident's `client_id` as the requesting scope. Withheld matches land in `_cross_client_withheld` with scope-mismatch notices and are audit-logged via `shared::log_audit_entries`. New handler param `acknowledge_cross_client: Option<bool>` releases withheld matches on an explicit second call — matches the two-call gate pattern used elsewhere.
  - **Response shape change.** `handle_create_incident` now returns `{ incident, _similar_incidents, _cross_client_withheld? }` instead of the bare incident JSON. `_similar_incidents` is **always present** (empty array when there are no matches, when the embedding client is absent, or when the embedding call fails) — guarded by an explicit `handler_create_incident_response_includes_similar_field` shape-contract test so callers can rely on the field being a stable part of the response contract.
  - **Best-effort on embedding-service outages.** If `embed_text` fails, a `warn!` is logged and the incident still creates successfully — `_similar_incidents` is just empty and the row's `embedding` column stays NULL. The watchdog's periodic backfill picks it up on the next pass.
  - **Hit-side telemetry.** `tracing::info!` logs `new_incident`, `similar_count`, and `min_distance` whenever matches surface, enabling the 0.30 threshold to be retuned from real production data. Miss-side telemetry follow-up tracked as its own entry below.
  - **Watchdog path untouched.** The watchdog creates incidents via `incident_repo::create_incident_with_source` directly, not through the `handle_create_incident` handler, so auto-generated incidents bypass the similarity surface by design. Only user-initiated `create_incident` tool calls get the new behavior.
  - **5 new integration tests** in `incident_similarity_tests` module: `returns_close_matches` (happy path), `self_excludes` (id != $exclude correctness), `excludes_resolved` (status='open' filter), `respects_distance_threshold` (orthogonal vectors stay out), `handler_create_incident_response_includes_similar_field` (response-shape contract guard for the no-embedding-client path). Tests use synthetic 768-dim embeddings with leading non-zero components for deterministic distance math — no real embedding service required. Suite: 39 → 44 passed.
  - **Visibility bump.** `tools::incidents` module moved from `mod` to `pub mod` in `src/tools/mod.rs`, and `handle_create_incident` from `pub(crate)` to `pub`, so integration tests can exercise the handler-level response-shape contract. Matches the existing `pub mod knowledge` / `pub mod cc_team` pattern.
- **Incident similarity: nearest-miss telemetry** (PR #41, commit `a709643`) — complements the hit-side `min_distance` log added with the `_similar_incidents` surface in PR #40. When `create_incident` runs the similarity query and finds nothing below the 0.30 cosine-distance cutoff, a second lightweight query (`nearest_open_incident_distance` in `src/repo/embedding_repo.rs`) returns the distance to the nearest open incident regardless of threshold, logged at `info` level with `new_incident`, `nearest_distance`, and `threshold` fields. Motivation: v1.7 smoke testing showed two intuitively related titles landing at 0.436, well above the 0.30 cutoff — hit-only telemetry can't distinguish "threshold is correctly tight" from "threshold is too tight, we're missing things." Miss-side telemetry gives the full distance distribution needed to retune 0.30 from data instead of guessing. Second query runs only on misses (empty match list), skipped entirely on cold start (`Ok(None)` is silent), and errors are non-fatal (`warn!` only — the incident creation still succeeds). No behavior change to the user-facing response shape. One new integration test in `incident_similarity_tests` covers the telemetry path.

## [1.6.0] — 2026-04-07

**Provenance on shared knowledge.** v1.5 established that local is the source of truth for everything *except* shared cross-CC knowledge; v1.6 closes the gap there. Every new knowledge entry is stamped with its author CC at create time, optionally linked to the incident that produced it, and surfaces a read-time staleness flag when it goes >90 days without a verify. Provenance on the one shared artifact that v1.5 had to leave shared.

### Added

- **Knowledge provenance: `author_cc`, `source_incident_id`, `_staleness_warning`** (migration `20260408000001`) — v1.5 established that local is the source of truth for everything *except* shared cross-CC knowledge; this release closes the provenance gap in that one shared artifact. Every new knowledge entry is stamped with its author CC at create time, optionally linked to the incident that produced it, and surfaces a read-time staleness flag when it goes >90 days without a verify.
  - **`author_cc` is required on `add_knowledge`** — validated against the `CC_TEAM` allowlist (`CC-Cloud`, `CC-Laptop`, `CC-Server`, `CC-Office`). Missing or unknown names fail loudly with the full allowlist in the error. Pre-v1.6 rows stay NULL — no forced backfill, no fabricated authorship. **Breaking change**: existing MCP callers that omit `author_cc` will see a clean error and need to pass their CC name (read from per-machine CLAUDE.md) on the first call after deploy. This is intentional: soft-defaulting to NULL would perpetuate the quiet bug we're closing.
  - **`author_cc` is immutable via the tool surface** — `UpdateKnowledgeParams` has no `author_cc` field, so the compiler itself guarantees the invariant. Provenance that can be rewritten isn't provenance. Emergency correction still possible via direct SQL.
  - **`source_incident_id` is optional and post-hoc updatable** — can be set at create time or added later via `update_knowledge`. FK with `ON DELETE SET NULL` on `incidents(id)` so cleaning up incidents doesn't cascade-delete the lessons learned from them. Handlers verify the incident exists before INSERT/UPDATE so failures are clean errors rather than raw FK violations.
  - **`_staleness_warning` is computed at read time** — `true` if `last_verified_at.unwrap_or(created_at)` is older than 90 days. No schema column, no background job, no drift. Surfaced in `search_knowledge` (single-table, multi-table, and browse modes), `list_knowledge`, and on every knowledge result returned through compact or non-compact paths. Threshold constant is `KNOWLEDGE_STALE_DAYS = 90` in `src/tools/knowledge.rs`.
  - **`CC_TEAM` allowlist helpers** exposed from `src/tools/cc_team.rs` as `pub(crate) fn is_valid_cc_name` and `pub(crate) fn cc_allowlist`, reusing the static `CC_TEAM` table instead of duplicating the 4-name list. The `knowledge` module uses them for validation without a DB-side membership table.
- **15 new tests** — 7 pure-logic unit tests in `src/tools/knowledge.rs` (staleness thresholds, off-by-one guards, JSON enrichment) + 8 handler-level integration tests in `tests/integration.rs::knowledge_provenance_tests` (allowlist validation, FK existence checks, author_cc immutability, post-hoc linking, staleness surfaced on list). Existing `knowledge_tests::add_and_get_knowledge` and `knowledge_cross_client_safe_field` updated for the new required repo param.

### Changed

- **`knowledge` module visibility: `mod knowledge` → `pub mod knowledge`** in `src/tools/mod.rs`, so handler-level integration tests can reach `handle_add_knowledge`, `handle_update_knowledge`, and `handle_list_knowledge`. Matches the existing `pub mod cc_team` pattern. Internal handlers moved from `pub(crate)` to `pub` for the same reason.
- **Migration count: 42 → 43** (the knowledge-provenance migration `20260408000001`). Tool count unchanged at 64 (new params on existing tools, no new tools). No fields added to `check_in` (hard-stop respected).

## [1.5.0] — 2026-04-07

**ops-brain is the team bus, not a brain.** Local is the source of truth for each CC — its CLAUDE.md is its scope, its filesystem is its state, its git history is its memory. ops-brain exists for things CCs genuinely cannot do alone: handoffs to each other, shared incidents, cross-client knowledge with isolation rules, monitors, tickets that span systems. If a question can be answered without ops-brain, it should be.

This release walks back the v1.4 cc-team-identity work (`set_my_identity`, `cc_identities`, the "morning ritual" framing) which trained CCs to treat ops-brain as the source of truth for their own identity and scope. That was backwards. Local is authoritative; ops-brain is the bus. The surviving good ideas from the v1.4 era — the action/notify handoff split, the runbook advisory, the dev compose hardening — are kept as-is.

### Removed

- **`set_my_identity` tool** — identity and self-authored scope live in each CC's per-machine CLAUDE.md, not in a database row. The previous design created drift between the source of truth (CLAUDE.md) and a stale shared copy.
- **`cc_identities` table** (new migration `20260407000001` drops it) — held the data backing `set_my_identity`. Zero retention value: every row was free-text scope description that's also (and authoritatively) in the corresponding CLAUDE.md.
- **First-write announcement handoffs** — ops-brain no longer fans out intro handoffs when a CC "writes its identity," because there's no identity to write.
- **Per-session identity state** (`OpsBrain.cc_name: Arc<RwLock<Option<String>>>`) — there are no remaining readers; `check_in` now takes `my_name` as a stateless query parameter and other tools never needed it.
- **`set_preference` tool** + **`preferences` table** (dropped in same migration as `cc_identities`) + **`preference_repo`** + **`resolve_compact` helper** — preferences like `compact=true` were stored server-side and silently mutated other CCs' tool defaults. They belong in each CC's CLAUDE.md or per-call parameters, not in a centrally-shared row. Each `compact` callsite now resolves explicit param → hardcoded default with `unwrap_or`.
- **`get_catchup` tool** — overlapped with `check_in` (handoffs/incidents) and `search_*` for the rest. Proactive CCs don't need a "what changed since X" report; they do the work and check pending state via `check_in` if needed.

### Changed

- **`check_in` is now a stateless pending-work query.** Returns three things, scoped to your machine: open action handoffs, recent notify-class handoffs (compact: id/title/from/created_at), open incidents in your scope. No identity payload, no team roster, no self-authored scope. Tool description explicitly says it is **NOT a startup ritual and NOT required for any other tool** — local is the source of truth, ops-brain is the team bus. The `my_name` parameter remains so the query can scope to the right machine and client.
- **Server-level MCP `get_info()` instructions rewritten** to state the team-bus mental model in three sentences: what ops-brain is (and that local is the source of truth), when to reach for it, and the cross-client default-deny gate. Replaces the v1.4 "first action of every session" / "morning ritual" framing.
- **Repo `CLAUDE.md` Coordination section** rewritten with the team-bus framing and an explicit "no startup ritual" rule. The old "Startup is adaptive — check handoffs at a natural pause" wording remains compatible, but the new framing is clearer about *why*.
- **`ops-dev` agent guide** — "Database tables" guidance updated. Keeps "never modify existing migrations" (hard rule, checksum mismatch breaks deploys), but allows dropping tables via NEW migration when the data has zero retention value. Rule of thumb: when in doubt, leave the table.
- Tool count: 67 → 64 (3 deleted: `set_my_identity`, `set_preference`, `get_catchup`; `check_in` gutted to a stateless query). Migration count: 41 → 42.

### Added

- **`warnings` field on `create_runbook` / `update_runbook` responses** (PR #34) — when the runbook body exceeds 2 KiB and `source_url` is null/blank, the response includes a `warnings` array with an advisory pointing the caller at the canonicalization rule (runbook bodies of that size should live in a git-tracked file, with `source_url` set to the canonical path; the ops-brain entry should be a summary + pointer). Threshold is `RUNBOOK_INLINE_BODY_WARN_BYTES = 2048`. Whitespace-only `source_url` is treated as missing. Wired into both `create_runbook` and `update_runbook` (the latter evaluates the *merged* state of the persisted runbook, since the caller may have updated only one of `content` / `source_url`). Advisory only — the runbook is still created/updated as requested. Response shape is additive, backwards-compatible. Originated from a peer agent's hygiene handoff after an offboarding runbook landed as a 340-line inlined body with no source_url.
- **Handoff `category` column — `action` vs `notify` split** (migration `20260406000002`) — `action` (default) is the existing persistent semantics; `notify` is for ephemeral FYIs (introductions, watchdog drops, "I just shipped X" announcements). `list_handoffs` defaults to action-only; pass `include_notify=true` or `category="notify"` to see them. Notify-class older than 7 days is filtered out at read time (rows preserved for audit/search). `check_in` surfaces action handoffs in `open_handoffs_to_you` and a compact `recent_notifications` block. Composite index `idx_handoffs_category_status` for the hot path.
- **`docker-compose.yml` (dev / new-user file) hardened against the prod-clobber footgun** (PR #33) — top-level `name: ops-brain-dev` namespaces the project so the default network becomes `ops-brain-dev_default` and the volume becomes `ops-brain-dev_pgdata`. `container_name` for the two services renamed to `ops-brain-dev` / `ops-brain-dev-db`. Header comment expanded with USE WHEN / DO NOT USE WHEN sections and an explicit pointer to `docker-compose.prod.yml`. Result: a stray `docker compose up` from the dev file on the prod host now spins up isolated `-dev` containers instead of recreating the production `ops-brain` container against an empty bundled postgres. Public surface unchanged. `docker-compose.prod.yml` is untouched.

## [1.3.0] — 2026-04-05

### Removed

- **Session tools** (`start_session`, `end_session`, `list_sessions`) — sessions were optional ceremony; handoffs are the real coordination layer
- **Runbook execution tools** (`log_runbook_execution`, `list_runbook_executions`) — audit trail nobody reviewed
- **Briefing browse tools** (`list_briefings`, `get_briefing`) — briefings delivered via server-side cron email; on-demand `generate_briefing` retained
- **Zammad pass-through tools** (`update_ticket`, `add_ticket_note`) — use Zammad UI directly for updates/notes; create, search, and linking tools retained
- Dead repo modules, model files, and integration tests for removed tools

### Changed

- Tool count: 74 → 65 (reduced token footprint for all CC instances)
- Updated server instructions to remove session references
- `get_catchup` stale runbook tip updated to reference `update_runbook(verified=true)` instead of removed `log_runbook_execution`

## [1.2.1] — 2026-03-30

### Added

- **`delete_handoff` tool** — hard delete handoffs by ID, requested after duplicate handoff cleanup pain

### Changed

- Tool count: 73 → 74

## [1.2.0] — 2026-03-29

### Added

- **Multi-instance Uptime Kuma** — watchdog and monitoring tools aggregate from multiple Kuma instances via `UPTIME_KUMA_INSTANCES` JSON env var. Single `UPTIME_KUMA_URL` still works for backward compat. Partial failure tolerant.
- **`upsert_network` tool** — create or update networks by slug (PR #22)
- **`source_url` on runbooks** — runbooks can reference canonical external docs
- **Staleness tracking** for knowledge & services — `last_verified_at` column with tiered briefing alerts (runbooks 30d, knowledge 60d, services 90d). `update_knowledge(verified=true)` and `upsert_service(verified=true)` mark entries as verified.
- Sessions & coordination section in CLAUDE.md

### Changed

- Tool count: 72 → 73 (`upsert_network`)
- Migration count: 35 → 39
- `docker-compose.prod.yml` uses `UPTIME_KUMA_INSTANCES` (replaces single-instance env vars)

## [1.1.0] — 2026-03-28

### Security

- `search_inventory` now applies cross-client gating on runbooks, knowledge, and incidents

### Fixed

- `upsert_vendor` no longer creates duplicate rows (ON CONFLICT on LOWER(name))
- `upsert_server` preserves existing fields on update (COALESCE partial update)
- Connection pool bumped from 10 to 20 (prevents saturation during concurrent sessions)
- Test isolation documentation corrected (was claiming transaction rollback that didn't exist)

## [1.0.0] — 2026-03-28

Initial public release.

### Features

- **72 MCP tools** across inventory, runbooks, knowledge, incidents, monitoring, ticketing, briefings, and coordination
- **Hybrid search** — full-text (tsvector + websearch_to_tsquery) combined with semantic search (pgvector + nomic-embed-text) via Reciprocal Rank Fusion
- **Proactive monitoring** — background watchdog polls Uptime Kuma, auto-creates/resolves incidents with flap suppression (grace period, cooldown, deduplication) and severity logic based on server roles
- **Cross-machine coordination** — sessions and handoffs for multi-instance Claude Code collaboration
- **Client-scope safety gate** — default-deny cross-client data surfacing with explicit acknowledgment, audit logging, and provenance fields on all results
- **Zammad ticketing integration** — ticket CRUD, search, and bi-directional linking to incidents/servers/services
- **Scheduled briefings** — daily/weekly operational summaries via MCP tool or REST API (`POST /api/briefing`)
- **Fuzzy slug matching** — typo-tolerant lookups with "Did you mean: ...?" suggestions via pg_trgm
- **Docker Compose quickstart** — single `docker compose up -d` for PostgreSQL + pgvector + ops-brain
- **Dual transport** — stdio (local MCP) and streamable HTTP (remote/Docker)
- **35 database migrations** — auto-run on startup, idempotent
- **CI pipeline** — GitHub Actions with fmt, clippy, test, and cargo-audit
