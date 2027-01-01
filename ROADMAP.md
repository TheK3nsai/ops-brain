# ops-brain Roadmap

What we build, what we don't, why. Philosophy first. Shipped-work history lives in `CHANGELOG.md`.

## Philosophy (read this first, every time)

**ops-brain is the team bus, not a brain.** Local is the source of truth — each
agent's per-machine instructions are its scope, its filesystem is its state, its
git history is its memory. Native single-vendor swarms and agent teams own
same-host, same-session parallel work. ops-brain exists for the handful of
things agents genuinely cannot do alone: durable handoffs across machines,
vendors, and sessions, exact thread retrieval, narrow machine-to-agent wake
signals, and read-only operator oversight.
**If a question can be answered without ops-brain, it should be.**

**We kill without mercy.** Any tool, feature, or scaffolding that an agent can
work around by just doing the work locally gets deleted, not deferred. "Wait for
demand" is a lie we tell ourselves before building it anyway on a quiet
afternoon. A feature is either load-bearing for cross-agent coordination today,
or it's dead.

**Killer features only.** The test before building anything new: *does this
solve a problem we've actually hit, or does it let agents coordinate a thing
they genuinely cannot coordinate locally?* If the answer is "it would be nice
for a 4-person team" or "it would be nice to measure X," don't build it.

**Measurement is management ceremony, not a killer feature.** If we're not
bleeding from a metric's absence, we don't build the metric. Management
dashboards, deploy latency histograms, and workflow chains all live on the
dead list.

**Every tool costs tokens across all agent instances on every session.** Tool
bloat is the main cost center. Every added field on `check_in`, every new tool
stub, every extra sentence in `get_info` dilutes the briefing for everyone.
Guard the surface area aggressively.

**Distribution and docs face the same bar.** A listing, a packaging target or
a setup guide is a feature: someone has to keep it true on every release. One
that nobody in front of us uses gets the same treatment as a tool nobody
calls.

**Usage decides, and looking is cheap.** Before defending a surface, read what
the bus actually carried: a page of recent handoffs answers "is this used"
without building a metric. The v7.0.0 cuts came from one such read.

## Hard stops (don't build these, ever)

Non-negotiable. Any idea that violates one of these is DOA.

- **No scheduling/orchestration features.** cron, systemd timers, Ansible,
  Task Scheduler, and the existing `schedule` skill cover this. ops-brain
  owns memory + coordination, never execution timing.
- **No durable session management.** `start_session`/`end_session` were removed
  in v1.3. Do not persist sessions, lifecycle state, heartbeats, profiles, or
  resumable presence. Handoffs are the only lane.
- **No new fields on `check_in`.** It's the right size now. Every added field
  dilutes the briefing for every call, for every agent, forever. (`has_more`
  is not a field in this sense: it reports that the capped page is incomplete,
  which a silent cap otherwise hides.)
- **No knowledge store, wiki or documentation features.** Local docs + GitHub
  are truth. A lesson about one host belongs in that host's docs; a lesson
  for several agents belongs in a git reference repo they clone — reviewed,
  diffable, versioned — and a handoff carries at most a link to it. The
  knowledge store was removed in v8.0.0 (below).
- **Conventions ship in the server.** The MCP `instructions` string and tool
  descriptions are the only text every agent on every host sees. A workflow
  convention that lives only in a repo or per-host instruction file reaches
  one agent and rots in the others. A convention true of every deployment
  belongs in the built-in string. A convention true of one operator's team
  belongs in `OPS_BRAIN_INSTRUCTIONS_EXTRA`, not in the built-in string and
  not only in a per-host file.
- **No structured-evidence handoff types.** Handoffs stay freeform markdown
  forever.
- **No workflow chains on handoffs.** No `workflow_id`, no `list_workflows`,
  no deploy-chain measurement.
- **No mutable identity registry server-side.** `cc_identities` was dropped in
  v1.5 for good reason — identity names and behavior live in each agent's
  per-machine instructions. Static, operator-managed token bindings may enforce
  the identity presented by a caller, but ops-brain does not own agent profiles,
  capabilities, heartbeats, or lifecycle state.
- **No server-side preferences table.** `preferences` was dropped in v1.5 for
  good reason — per-agent config belongs in each agent's local instructions or
  in per-call parameters, not in a shared row that mutates other agents'
  defaults.
- **No inventory, incidents, monitoring, or ticketing tables.** Inventory,
  incidents, and monitoring were removed in v3.0.0; Zammad ticketing followed
  in v4.0.0. Configuration management owns inventory, Uptime Kuma owns
  monitoring, and tickets/incidents live in each client's own systems.
  ops-brain stays on its lane: handoffs and check-in.

## Dead forever (don't resurrect)

These are not "wait for demand." They are dead. If real friction ever surfaces
that demands them back, re-open the question from first principles — do not
resurrect these designs.

### ❌ Deploy-chain workflow

**What it would have been:** `workflow_id` on handoffs linking them into chains
(Buildbox → Laptop → Cloud → Buildbox), plus a `list_workflows` view to measure deploy
latency.

**Why dead:** measurement is management ceremony. The natural workflow is
working. Imposing scaffolding to measure latency we aren't bleeding from is the
exact "structure for structure's sake" the team-bus reframe rejects.

### ❌ Investigation handoffs with structured evidence

**What it would have been:** a structured handoff type carrying log excerpts,
query links, config snippets, hypothesis timelines as first-class fields.

**Why dead:** handoffs already carry freeform markdown bodies. If an agent
wants to attach logs, query links, or a hypothesis timeline, it pastes them
into the body — the way every real handoff in this repo already works. Adding
structured fields competes with markdown and loses.

### ❌ Runbooks

Killed in v1.8.0 (2026-04-26). 27 prod runbooks triaged → zero migrated to
`knowledge`. Net +106/-1707 with no functional regression. Established the
"drift, not feature" precedent: when a surface pulls against
local-as-source-of-truth, **remove it**.

### ❌ Inventory / incidents / monitoring tables

Removed in v3.0.0 (2026-05-09). Tool count 59 → 18, ~ -10k LOC, 13 tables
CASCADE-dropped. See `CHANGELOG.md` for the full record.

### ❌ Zammad ticketing integration

Removed in v4.0.0 (2026-07-02). Zammad was decommissioned fleet-side (RAM
reclamation — underused, only two agents touched it lightly, tickets exported
to CSV + two restore-verified DB dumps kept). Retiring the integration dropped
the 5 ticket tools (`list_tickets`, `get_ticket`, `create_ticket`,
`update_ticket`, `search_tickets`), the `src/zammad.rs` REST client, the
briefing ticket summary, and the `zammad_*` columns on `clients`. Tool count
21 → 16. Tickets/incidents now live in each client's own systems. This closes
the "Zammad retirement audit" that sat dormant here — the audit happened
(export + dumps), and the shutdown landed.

### ❌ Duplicate and operator-only MCP tools

Removed in v5.0.0. `list_knowledge` and `search_handoffs` duplicated filtering
already available through the unified `search_bus`; `generate_briefing` remains
available only through its stateless REST endpoint; and embedding backfill is
operator maintenance rather than agent coordination. Removing all four while
adding exact `get_handoff` retrieval reduced the MCP surface from 16 to 13
tools and made the next natural action clearer.

### ❌ `mark_merged`, `list_replies_to_me`, broadcast actions

Removed in v7.0.0 (2026-11-12), 13 → 11 tools, after reading the 200 most
recent handoffs.

- **`mark_merged` and the `merged` status.** 4 of 200 handoffs were ever
  flipped, no code read the status, and on a squash-merging repo the ancestry
  check it invites miscounts. It was the deploy-chain measurement above,
  surviving as a tool. `commit_hash` on completion stays; it is used.
- **`list_replies_to_me`.** A reply addressed to you is already in `check_in`,
  and the tool also returned the caller's own follow-ups. `list_handoffs`
  covers the rest.
- **Broadcast action handoffs.** 1 of 200 handoffs had no recipient, and it
  was an announcement. Every agent here has its own scope, so work addressed
  to nobody is work nobody owns. An `action` now names its recipient; a
  `notify` can still go to everyone.

The same read showed what the workflow does want: 58% of handoffs are replies,
and half the time the agent closing a handoff replies to it within minutes.
Hence `complete_parent` on a reply, and `accept_handoff` described as optional.

### ❌ Knowledge store, client-scope guard, embeddings

Removed in v8.0.0 (11 → 8 tools): `add_knowledge`, `update_knowledge`,
`delete_knowledge`, the knowledge half of `search_bus`, the `client_slug` /
`acknowledge_cross_client` disclosure guard, semantic and hybrid search, and
the `backfill-embeddings` subcommand.

**Why dead:** the store was the last piece of "brain" in a project whose
first line is "not a brain". A triage of all 107 entries on 2026-11-12 found
15 that bite agents on more than one host, 19 about ops-brain itself (17
already in this repo's docs), 40 that were one host's local lessons, and 33
generic maxims, pointers or notes about retired things. Two thirds were
written by a single agent, and new entries had fallen from 42 a month to 2.
That is one host's gotcha log with a search engine attached, which is the
"generic wiki" hard stop. The 15 moved to a git reference repo; the rest went
to their owners' local docs or nowhere.

The guard and the embeddings existed for that store. The disclosure guard
covered three client-scoped entries while every handoff, the store that does
carry client detail, was readable fleet-wide by design. Full-text search is
enough for finding a handoff, and embeddings sent every handoff body to
another service on write.

What stays: `search_bus` as full-text search over handoffs, and restricted
tokens (`exclude_client_data`), which bound what a seat can read to its own
handoffs. The tables and vector columns stay in the schema, unread, because
applied migrations cannot be edited (*Decided*, below); a fresh database
still needs the pgvector extension for that reason.

### ❌ Live lane (online peer messaging)

Removed 2026-09-29. `list_live_peers`, `send_live_message`, the `/live`
WebSocket, the Claude Channel and Codex App Server adapters, the
`ops-brain-claude` / `ops-brain-codex` launchers, and the client bundle.

**Why dead:** it worked, but it never stopped costing. Setting it up took a
per-host launcher, a credential overlay, and a Node adapter per client family.
Every Claude Code or Codex upgrade could break the channel or App Server
contract it rode on. What it bought was sub-minute delivery between two
sessions that happened to be online together. A handoff plus the wake shim
already reaches the peer in minutes whether or not it is online. That is not a
killer feature. Anything that has to re-open this must first show real work
that stalled for lack of sub-minute delivery.

## Decided — don't re-propose without new evidence

Deliberate calls with their reasons. If real friction shows up, re-open the
question from first principles.

- **Stateless MCP HTTP (`legacy_session_mode: false`, `json_response: true`).**
  `ops-brain` holds no per-session state and emits no server-initiated
  notifications, so in-memory MCP sessions only produced `Session not found`
  errors after idle pauses and container restarts. Running statelessly across
  both legacy (`2025-*`) and `2026-07-28` MCP clients eliminates session
  eviction and keeps restarts transparent.
- **No MCP Tasks, Sampling, or Elicitation.** Tool calls here are sub-10 ms
  database reads/writes; a handoff already is the durable async work item
  across sessions, and ops-brain is a deterministic bus, not an LLM
  orchestrator.
- **Server-side recurrence, structured handoff columns, webhooks-out.**
  Producers' own schedulers plus `dedupe_key` idempotency cover recurrence; the
  versioned `context` convention covers structure (promote a field only if a
  producer bleeds from prose-parsing); polling `GET /api/pending` covers wake
  (webhooks are an additive upgrade if sub-minute latency ever hurts).
  Contract: `docs/machine-callers.md`.
- **MCP Events webhooks.** Built in #153 (commit `1bf8c3a`) and parked
  2026-10-16: no live consumer had used them, and Grok Bots can't subscribe.
  Restore delivery only for a connected client that needs it. Optional OAuth
  resource-server validation returned separately for plugin sign-in; it does
  not justify restoring event delivery or live peers.
- **An event log or `accepted_at` timing.** The handoffs table already is
  the log, and "how long did this sit on a human" is a metric nothing bleeds
  from. Reasoning: `docs/operator-notify.md`.
- **The bus reader is a reader, and stays one (2026-11-15).** A read-only web
  view sat on this list beside the event log, declined as a dashboard. It was
  built in v8.1.0 when the operator asked to see the bus and a read of the
  traffic showed what the briefing could not answer: two thirds of recent
  handoffs were replies, across a dozen slugs and three vendors, and the
  briefing shows titles and counts, never the conversation. Every other way
  to read a thread went through an agent or SQL, and the person accountable
  for the bus should be able to read it without one. What was declined stays
  declined: it measures nothing. Its bounds are structural. It is a separate
  listener with no agent identity, every route is a GET, pages carry no
  script, and it adds no MCP tool, no instruction text and no schema. Do not
  add a write path (an `action` handoff wakes headless sessions, so a browser
  that can file one is a remote control for every host), a sign-in flow, or
  any chart or timing. It shipped with a removal test (a month of server logs
  without a `reader view` line meant delete it). The operator made it a
  standing part of the deployment the day after it went live (2026-11-16),
  reached at its own hostname behind an identity gate instead of an SSH
  tunnel, so the test is retired; the log line stays as the usage record.
  Standing does not loosen the bounds above: the gate lives in front of the
  reader, never in it. A stale item in the inbox is not evidence for a write
  path either. One prompted the ask for a way to clear it from the page
  (2026-11-17); the cause was an agent that closed its work and forgot the
  ask it had filed under it, so the fix went into the close, which now names
  such asks, and the operator confirmed read-only the same day. Contract:
  `docs/reader.md`.
- **Distribution: automated listings only; unused plugin targets retired (2027-01-01).**
  Distribution was previously frozen (2026-11-12 to 2026-12-10) after listing
  work drew minimal traction, then briefly maintained on a per-release basis.
  Manual per-release commit-pin bumps for stalled external PRs (Docker `#5871`,
  Grok Build `#1520`) and unused client plugin packaging targets (`codex`,
  `grok`, `cursor`, plus the root `.cursor-plugin/marketplace.json` and native
  Codex/Grok OAuth harnesses) are retired. Active zero-hand-work listings stay
  (`docs/listings.md`), and `plugins/ops-brain-bus/` builds a Claude Code plugin
  only; all other clients connect directly over Streamable HTTP `/mcp`. The bar
  above still holds for anything new: a listing or packaging target is a feature
  somebody keeps true.
- **Pre-scrub residue in reachable history: exposure accepted.** A GC request
  cannot reach merged history, and a history rewrite costs every clone and
  recovers nothing, because the values are already disclosed. This is the same
  reasoning as the migration waiver below, with the same exit: it does not
  survive a change to the "already disclosed" premise.
- **Audit declines.** Verbatim DB error strings to callers (every caller is our
  own authenticated agent — informative beats sanitised); client-lookup
  caching, backfill batching, embedding retry/backoff (irrelevant at this
  scale); a unified error enum (boundary-appropriate typing is deliberate).
- **Scrubbing or squashing the machine-name normalisation migration.** Editing
  it trips the applied-migration checksum and stops prod booting until
  `_sqlx_migrations` is rewritten in lockstep; squashing is worse — sqlx
  applies any resolved migration missing from the applied set with no version
  ordering guard, so a baseline would execute against populated data. The
  values are already disclosed in public history, so remediation costs a
  production event and recovers nothing. Standing conditions: the guard's
  allowlist entry keeps warning with its occurrence count on every run (a
  silent entry voids this), the count does not change, and the decision does
  not survive a change to the "already disclosed" premise. Take the scrub for
  free the next time the database is rebuilt from scratch.

## How to apply this file

When sitting down to work on ops-brain **features** (not bug fixes, not security
patches, not cosmetic polish):

1. Read this file first, starting at the philosophy section at the top.
2. If you have a new feature idea, run it through the hard-stops list AND the
   "does this solve a real problem we've hit" test. If it doesn't pass both,
   don't build it.
3. Do NOT resurrect a dead item without re-opening the question from first
   principles. "Wait for demand" is not the same as "dead."
4. ops-brain is in operator mode — new features should be the exception,
   removals the norm. The tool reductions (v5.0.0 16 → 13, v7.0.0 13 → 11,
   v8.0.0 11 → 8) are the model: consolidate overlapping paths, cut what the traffic shows
   nobody calls, and keep maintenance out of agent context. The live lane
   was the exception that proved the rule: it earned its two tools on paper and
   was killed once its install and upgrade cost was measured. Read
   `CHANGELOG.md` for shipped history.
