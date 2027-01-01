# Listings

Where ops-brain is published, and how each listing stays current.

Active listings update automatically from releases or need changes only when MCP
tool names change. Manual per-release pin bumps for stalled external catalog PRs
were retired on 2027-01-01 (`ROADMAP.md` → *Decided*).

## Active listings

| Where | State | How it updates |
|---|---|---|
| [Official MCP Registry](https://registry.modelcontextprotocol.io/) as `io.github.TheK3nsai/ops-brain` | live | The release workflow publishes `server.json` through GitHub OIDC after the image push, on `v*` tags only. |
| [GitHub MCP Registry](https://github.com/mcp) as `io.github.TheK3nsai/ops-brain` | live (accepted 2026-10-20) | Draws from the Official MCP Registry entry ([`v0/servers?search=ops-brain`](https://registry.modelcontextprotocol.io/v0/servers?search=ops-brain)); no separate publish step. |
| [Glama](https://glama.ai/mcp/servers/TheK3nsai/ops-brain) | claimed; license A; auto-release on | Glama re-syncs on push; after a `v*` tag, **Repository → Sync Server** forces a refresh if desired. Its check config is the admin form, snapshot in [`contrib/glama/`](../contrib/glama/). |
| [HOL Guard](https://github.com/hashgraph-online/hol-guard/blob/main/contributions/mcp-servers/mcp.ops-brain.json) catalog as `mcp.ops-brain` | listed (stdio entry, opt-in); `hashgraph-online/hol-guard#5255`; v8.0.0 8-tool list landed in [`#7615`](https://github.com/hashgraph-online/hol-guard/pull/7615) | No version pin; bump the entry only if MCP tool names change. |
| [mcprush](https://mcprush.com/thek3nsai/ops-brain-mcp) as Ops Brain MCP | listed automatically by mcprush | Indexes the `thek3nsai/ops-brain` container image; nothing to bump. |

## Retired / no longer bumped

These submissions sat unreviewed or targeted retired packaging formats and are
no longer bumped on releases:

- **Docker MCP Catalog** (`docker/mcp-registry#5871`): pinned at v8.3.1
  `142f4cc`; no longer retargeted by hand.
- **Grok Build catalog** (`xai-org/plugin-marketplace#1520`): pinned at v8.3.1
  `142f4cc` (plugin 0.3.1); Grok CLI plugin packaging was retired.
- **Grok, Grok Bot and Cursor marketplaces** (x.ai form, 2026-10-17): root
  `.cursor-plugin/marketplace.json` and the Cursor/Grok plugin targets were
  retired; Grok Bot connects directly via Remote HTTPS `/mcp`.
- **mcp.so** (`chatmcp/mcpso#1`): pending submission, not chased.

## Glama check

Glama builds its own image from a form (base image, build steps, CMD, env schema, placeholders), wraps the CMD with `mcp-proxy`, and checks `initialize` + `tools/list` over stdio.

[`contrib/glama/form.json`](../contrib/glama/form.json) holds the values to paste:

1. Install PostgreSQL 17 and pgvector from Debian trixie main, plus `curl` and `jq`.
2. Pull the `ghcr.io/thek3nsai/ops-brain:latest` linux/amd64 binary: resolve the manifest, verify the manifest and layer digests, and take `app/ops-brain` from the topmost layer that has it. A missing binary fails the build.
3. Install [`ops-brain-glama.sh`](../contrib/glama/ops-brain-glama.sh) from the clone at `/app`. It starts a throwaway trust-auth Postgres on loopback, creates the `vector` extension, unsets every token variable, and execs ops-brain on stdio.

The placeholders are dummies the script overrides. The check runs the latest *released* binary, not the synced commit, so between a merge and the next tag it tests the previous release.

## On each release

The `v*` tag's release workflow publishes the container image and the Official MCP
Registry entry, which the GitHub MCP Registry draws from automatically. Glama
re-syncs on push and has auto-release enabled (**Repository → Sync Server**
forces an immediate refresh if needed). HOL Guard has no version pin and needs
an edit only if MCP tool names change.

Not done: hand-bumping pinned third-party catalog PRs, chasing pending reviews,
or submitting to another catalog without somebody having asked for it there.
