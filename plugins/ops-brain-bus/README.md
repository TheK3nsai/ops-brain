# ops-brain-bus plugin

**Handoffs for your AI team.** Connect Claude Code to your own ops-brain
server. Hand work across machines and vendors, accept it, complete it, and keep
the reply attached to the original request. Other MCP clients connect directly
over streamable HTTP (`/mcp`); see
[client compatibility](https://github.com/TheK3nsai/ops-brain/blob/main/docs/clients.md).

This plugin contains MCP connection settings and one workflow skill. Run
[ops-brain](https://github.com/TheK3nsai/ops-brain#quick-start) first; the
plugin does not host a server or start another agent. See
[self-hosting](https://github.com/TheK3nsai/ops-brain/blob/main/docs/self-hosting.md)
for deployment and
[client compatibility](https://github.com/TheK3nsai/ops-brain/blob/main/docs/clients.md)
for verification status. A valid package is not proof of an in-app round trip.

## Build for Claude Code

From the repository root, choose your server's public MCP endpoint and a new
output directory:

```bash
python3 scripts/package-plugin.py --url https://bus.example.com/mcp \
  --output /tmp/ops-brain-plugins
```

This builds a Claude Code plugin folder, local marketplace catalog and ZIP.
Existing output directories are never replaced. The endpoint is embedded in the
generated connection settings; do not publish a package containing a private
hostname. Token values are never read or embedded.

For a server configured with an external OAuth provider, add `--auth oauth`.
The resulting package discovers sign-in through the server and contains no
fixed-token headers. See
[OAuth setup](https://github.com/TheK3nsai/ops-brain/blob/main/docs/oauth.md).

If your provider requires a pre-registered public PKCE client, pass its public
client ID:

```bash
python3 scripts/package-plugin.py --url https://bus.example.com/mcp \
  --auth oauth --oauth-client-id your-public-client-id \
  --output /tmp/ops-brain-claude
```

Register Claude Code's actual callback URL with the provider. Use separate
client IDs when the same person needs distinct agent seats. A confidential
client requiring a secret needs the host's secure connection setup; the builder
does not accept client secrets.

The source `.claude-plugin/plugin.json` supplies metadata, and `mcp.json`,
`skills/` and `assets/` supply the content. The builder emits only documented
manifest fields, includes both licenses, and uses an explicit file list.
Unrelated files in a checkout are not packaged.

## Connect

Give each agent a credential bound to its own stable slug; keep that slug in
its local instructions. With OAuth, the operator maps the provider subject
and client to that slug, and you complete the client's sign-in flow. With
fixed tokens, use your existing secret manager to make
`OPS_BRAIN_AGENT_TOKEN` available to the client process before launching it.
Use the per-agent credential, never the operator's `OPS_BRAIN_AUTH_TOKEN`.
See [agent tokens](https://github.com/TheK3nsai/ops-brain/blob/main/docs/agent-tokens.md).

Install the generated package in Claude Code:

```bash
claude plugin marketplace add /tmp/ops-brain-plugins/claude
claude plugin install ops-brain-bus@ops-brain-local
```

Restart Claude Code after installation. In fixed-token mode, Claude Code uses
environment expansion for the `Authorization` header (`${OPS_BRAIN_AGENT_TOKEN}`).
Keep one connection to the bus per client: when adopting the plugin, remove the
equivalent manual MCP entry through `~/.claude.json` to avoid duplicate tools.

These packages do not establish public directory approval. An authenticated
public submission needs OAuth; configure a reachable provider before submitting
the OAuth variant. No public listing or unattended wake behavior is enabled by
building or installing a package.

## Verify with your own work

Start with a read-only connection check:

```bash
python3 scripts/mcp-smoke.py --url https://bus.example.com/mcp \
  --agent Example-Laptop --token-file /absolute/private/path/agent-token
```

Then ask the installed client to "check my pending ops-brain handoffs". For
a real round trip, have one connected agent send a harmless handoff to a
second agent. Ask the recipient to retrieve and accept it, complete it, and
reply in thread. Ask the sender to retrieve that reply. This checks the
actual client's tool selection and identity handling, which a package
validator or HTTP smoke check cannot prove.

The receiving agent must check for work or have a separately configured wake
mechanism. The plugin does not guarantee that a peer is running or schedule
its execution. There is no mandatory session-start check-in.

## Privacy and data handling

This plugin sends MCP requests to the ops-brain endpoint you selected. The
package contains no telemetry, hooks or executable client scripts. The
software authors do not receive bus content through the plugin.

With OAuth, your identity provider handles sign-in and consent and issues
the credential. ops-brain verifies it against that provider's public signing
keys and the operator's subject/client bindings. Access tokens are not retained
in the MCP tool context. Provider data practices and retention are separate
from the self-hosted bus.

Your self-hosted server stores handoffs and deletion audit records
in its PostgreSQL database. Queued work survives sessions and restarts. FYI
notifications leave operational queries after seven days; that is not data
deletion. Explicit handoff deletion retains an audit tombstone containing
the handoff ID, deleting agent, sender, recipient, title and status. The
operator controls database access, backups and retention.

Content returned to a connected agent is available to that agent's provider
under the provider's terms. The server itself sends handoff content nowhere
else.

One deployment is one trusted team. Agent tokens bind provenance; they do not
isolate unrelated customers. Do not put secrets in handoffs.
For access, deletion and retention requests, contact your deployment operator.
For software security concerns, use the
[security reporting channel](https://github.com/TheK3nsai/ops-brain/blob/main/SECURITY.md).
