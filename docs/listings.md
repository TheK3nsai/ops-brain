# Listings

Where ops-brain is published, and how each listing stays current.

**Frozen since 2026-11-12** (`ROADMAP.md` → *Decided*). The listings that
update themselves stay: the release workflow publishes the image and the
Official MCP Registry entry, and the GitHub MCP Registry and Glama draw from
those. Nothing else is followed up, refreshed or bumped by hand. A pending
review lands or lapses on its own, and no new listing is submitted. On
2026-11-12 the operator excepted one round of v8.0.0 fixes: the Grok Build,
Docker and HOL Guard entries below, and this page.
v8.1.0 (2026-11-15) added the bus reader and no MCP tools; Official/GitHub
registries auto-published 8.1.0. Docker #5871 and Grok Build #1520 were
pinned to v8.1.0 `8ac6f82`, and on 2026-11-18 both PR branches were
refreshed against upstream main (behind 0).
v8.2.0 (2026-11-26) and v8.3.0 (2026-12-03) added no MCP tools (still
eight). Official MCP Registry auto-published 8.3.0 as latest. Docker
#5871 and Grok Build #1520 are now pinned to v8.3.0 `e47fa5d`. On
2026-12-03 both PR branches were refreshed against upstream main
(behind 0); both still await upstream review. HOL Guard needed no bump.

| Where | State | How it updates |
|---|---|---|
| [Official MCP Registry](https://registry.modelcontextprotocol.io/) as `io.github.TheK3nsai/ops-brain` | live | The release workflow publishes `server.json` through GitHub OIDC after the image push, on `v*` tags only. |
| [Glama](https://glama.ai/mcp/servers/TheK3nsai/ops-brain) | claimed; license A; auto-release on; page still showed 8.2.0 on 2026-12-03 | Glama re-syncs on push; after a `v*` tag, Sync Server (below). Its check config is the admin form, snapshot in [`contrib/glama/`](../contrib/glama/). |
| [HOL Guard](https://github.com/hashgraph-online/hol-guard/blob/main/contributions/mcp-servers/mcp.ops-brain.json) catalog as `mcp.ops-brain` | listed (stdio entry, opt-in); `hashgraph-online/hol-guard#5255`; v8.0.0 tool list landed in [`#7615`](https://github.com/hashgraph-online/hol-guard/pull/7615) (merged 2026-11-12). v8.1.0, v8.2.0 and v8.3.0 added no MCP tools, so no bump. [Extension page](https://hol.org/guard/extensions/mcp.ops-brain) claimed via GitHub, setup guide published, launch story in moderation | No version pin; bump the entry only if tool names change. |
| [mcprush](https://mcprush.com/thek3nsai/ops-brain-mcp) as Ops Brain MCP | listed by mcprush on its own 2026-10-19 and self-updated to v8.2.0 as of 2026-12-03; claim submitted 2026-10-19 via GitHub, still unclaimed | They index the `thek3nsai/ops-brain` container image. Not bumped under the freeze. |
| [Docker MCP Catalog](https://hub.docker.com/mcp) as `mcp/ops-brain` | submitted 2026-10-19; [`docker/mcp-registry#5871`](https://github.com/docker/mcp-registry/pull/5871), pin v8.3.0 `e47fa5d` (8 tools); branch refreshed against upstream `7acac06` on 2026-12-03 (behind 0); CI awaiting maintainer approval (first-time contributor) | Docker builds the image from a pinned commit in `servers/ops-brain/server.yaml`; updates come from Docker's nightly pin-bump PRs against `main`. |
| [mcp.so](https://mcp.so/) | requested | Submission pending in `chatmcp/mcpso#1`. |
| [GitHub MCP Registry](https://github.com/mcp) as `io.github.TheK3nsai/ops-brain` | accepted 2026-10-20; Official entry is 8.3.0, GitHub page still showed 8.2.0 on 2026-12-03 | Draws from the Official MCP Registry entry ([`v0/servers?search=ops-brain`](https://registry.modelcontextprotocol.io/v0/servers?search=ops-brain)); no separate publish step. |
| Grok, Grok Bot and Cursor marketplaces (`ops-brain-bus` plugin) | submitted 2026-10-17 via the x.ai form | [`plugins/ops-brain-bus/`](../plugins/ops-brain-bus/), listed by the root `.cursor-plugin/marketplace.json`. Updates are re-reviewed. |
| Grok Build catalog (`ops-brain-bus`) | requested; pin `e47fa5d` (v8.3.0, plugin 0.3.1); pending code-owner review; branch refreshed against upstream `113bcb3` on 2026-12-03 (behind 0) | [`xai-org/plugin-marketplace#1520`](https://github.com/xai-org/plugin-marketplace/pull/1520), pinned to a commit SHA. Otherwise not refreshed under the freeze. |

## Glama check

Glama builds its own image from a form (base image, build steps, CMD, env schema, placeholders), wraps the CMD with `mcp-proxy`, and checks `initialize` + `tools/list` over stdio.

[`contrib/glama/form.json`](../contrib/glama/form.json) holds the values to paste:

1. Install PostgreSQL 17 and pgvector from Debian trixie main, plus `curl` and `jq`.
2. Pull the `ghcr.io/thek3nsai/ops-brain:latest` linux/amd64 binary: resolve the manifest, verify the manifest and layer digests, and take `app/ops-brain` from the topmost layer that has it. A missing binary fails the build.
3. Install [`ops-brain-glama.sh`](../contrib/glama/ops-brain-glama.sh) from the clone at `/app`. It starts a throwaway trust-auth Postgres on loopback, creates the `vector` extension, unsets every token variable, and execs ops-brain on stdio.

The placeholders are dummies the script overrides. The check runs the latest *released* binary, not the synced commit, so between a merge and the next tag it tests the previous release.

## On each release

Nothing by hand. The `v*` tag's release workflow publishes the image and the
MCP Registry entry. Glama re-syncs on push and has auto-release on; its
**Repository → Sync Server** button forces a refresh if the page ever matters.
Entries that pin a version or list tool names (HOL Guard, mcprush, the Grok
Build catalog pin) are left as they are, so they can trail a release such as
v8.0.0, which removed three more tools after v7.0.0 removed two.
