use clap::Parser;

#[derive(Parser, Debug, Clone)]
#[command(name = "ops-brain", about = "Team handoff bus MCP server")]
pub struct Config {
    /// Database connection URL
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: String,

    /// Transport mode: stdio or http
    #[arg(long, env = "OPS_BRAIN_TRANSPORT", default_value = "stdio")]
    pub transport: String,

    /// HTTP listen address (for http transport)
    #[arg(long, env = "OPS_BRAIN_LISTEN", default_value = "0.0.0.0:3000")]
    pub listen: String,

    /// Auth token (for http transport)
    #[arg(long, env = "OPS_BRAIN_AUTH_TOKEN", hide_env_values = true)]
    pub auth_token: Option<String>,

    /// Explicitly serve HTTP without authentication. Without this flag, a
    /// missing or blank OPS_BRAIN_AUTH_TOKEN aborts startup on the http
    /// transport — an empty env var must never silently mean "open server".
    #[arg(long, env = "OPS_BRAIN_DEV_NO_AUTH", default_value_t = false)]
    pub dev_no_auth: bool,

    /// Machine tokens for the REST ingestion path (http transport only).
    /// JSON array of scoped token bindings, e.g.:
    /// `[{"token":"...","from_agent":"Example-Host1","client":"example",
    ///    "agents":["Claude-Example"],"scopes":["create","read"]}]`
    /// Each token is limited to `POST /api/handoff` ("create" scope) and/or
    /// `GET /api/pending` ("read" scope) for the listed agents — never /mcp.
    #[arg(long, env = "OPS_BRAIN_MACHINE_TOKENS", hide_env_values = true)]
    pub machine_tokens: Option<String>,

    /// Per-agent tokens for interactive MCP sessions (http only).
    /// JSON array of identity-bound token bindings, e.g.:
    /// `[{"token":"...","from_agent":"Claude-Laptop","client":"acme"}]`
    /// Each token reaches `/mcp` only (never REST)
    /// with its `from_agent` bound server-side: MCP write tools reject a
    /// mismatching claimed identity. The main bearer stays unbound as operator
    /// break-glass. Secrets must be distinct from the main and machine tokens.
    #[arg(long, env = "OPS_BRAIN_AGENT_TOKENS", hide_env_values = true)]
    pub agent_tokens: Option<String>,

    /// Optional external OAuth resource-server config (JSON); see docs/oauth.md.
    #[arg(long, env = "OPS_BRAIN_OAUTH_CONFIG", hide_env_values = true)]
    pub oauth_config: Option<String>,

    /// Canonical public HTTPS MCP URL used for OAuth resource discovery.
    #[arg(long, env = "OPS_BRAIN_OAUTH_RESOURCE_URL")]
    pub oauth_resource_url: Option<String>,

    /// One deployment-local line appended to the built-in MCP instructions.
    /// Use it for a rule that is true of this operator's team and false of
    /// every other deployment. Blank omits it. See `tools::resolve_instructions`.
    #[arg(long, env = "OPS_BRAIN_INSTRUCTIONS_EXTRA")]
    pub instructions_extra: Option<String>,

    /// Comma-separated allowed Host header values for HTTP transport (DNS-rebind mitigation
    /// added in rmcp 1.4). Defaults to loopback only — public deployments behind a reverse
    /// proxy must list their public hostname (e.g. `ops.example.com,ops.example.com:443`).
    #[arg(long, env = "OPS_BRAIN_ALLOWED_HOSTS")]
    pub allowed_hosts: Option<String>,

    /// Address for the bus reader, a read-only web view of the handoffs (http
    /// transport only). Unset or blank leaves it off. See docs/reader.md.
    #[arg(long, env = "OPS_BRAIN_READER_LISTEN")]
    pub reader_listen: Option<String>,

    /// Password the reader asks for over HTTP Basic authentication (any
    /// username). Required unless the reader listens on a loopback address.
    #[arg(long, env = "OPS_BRAIN_READER_TOKEN", hide_env_values = true)]
    pub reader_token: Option<String>,

    /// Slug whose open queue is the reader's inbox. Defaults to `Operator`,
    /// as the briefing does.
    #[arg(long, env = "OPS_BRAIN_READER_OPERATOR")]
    pub reader_operator: Option<String>,

    /// UTC offset the reader shows times in, such as `-04:00`. Defaults to UTC.
    #[arg(long, env = "OPS_BRAIN_READER_UTC_OFFSET", allow_hyphen_values = true)]
    pub reader_utc_offset: Option<String>,

    /// Run database migrations on startup
    #[arg(
        long,
        env = "OPS_BRAIN_MIGRATE",
        default_value_t = true,
        default_missing_value = "true",
        num_args = 0..=1,
        action = clap::ArgAction::Set,
    )]
    pub migrate: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    // None of the compose files use `env_file:`, so a var missing from their
    // `environment:` list never reaches the container, whatever `.env` says.
    #[test]
    fn prod_compose_passes_every_env_var() {
        use clap::CommandFactory;
        const NEVER_IN_COMPOSE: &str = "OPS_BRAIN_DEV_NO_AUTH";
        let cmd = Config::command();
        let vars: Vec<String> = std::iter::once(&cmd)
            .chain(cmd.get_subcommands())
            .flat_map(|c| c.get_arguments())
            .filter_map(|arg| arg.get_env())
            .map(|env| env.to_string_lossy().into_owned())
            .filter(|var| var != NEVER_IN_COMPOSE)
            .collect();

        for (file, compose) in [
            (
                "docker-compose.prod.yml",
                include_str!("../docker-compose.prod.yml"),
            ),
            ("docker-compose.yml", include_str!("../docker-compose.yml")),
            (
                "docker-compose.example.yml",
                include_str!("../docker-compose.example.yml"),
            ),
        ] {
            let listed = |var: &str| {
                let entry = format!("- {var}=");
                compose.lines().any(|l| l.trim_start().starts_with(&entry))
            };
            let missing: Vec<&String> = vars.iter().filter(|var| !listed(var)).collect();
            assert!(
                missing.is_empty(),
                "add `- VAR=${{VAR:-}}` to {file} for: {missing:?}"
            );
            assert!(
                !compose.contains(NEVER_IN_COMPOSE),
                "{NEVER_IN_COMPOSE} must never appear in {file}, comments included"
            );
        }
    }

    // clap prints `[env: VAR=value]` for any env-backed arg unless
    // hide_env_values is set. Secret-bearing args must hide the value so
    // `ops-brain --help` cannot leak live credentials (Dec 3 prod incident).
    #[test]
    fn secret_env_values_are_hidden_from_help() {
        use clap::CommandFactory;

        const SECRET_ENVS: &[&str] = &[
            "DATABASE_URL",
            "OPS_BRAIN_AUTH_TOKEN",
            "OPS_BRAIN_MACHINE_TOKENS",
            "OPS_BRAIN_AGENT_TOKENS",
            "OPS_BRAIN_OAUTH_CONFIG",
            "OPS_BRAIN_READER_TOKEN",
        ];

        let mut cmd = Config::command();
        let help = cmd.render_help().to_string();
        for name in SECRET_ENVS {
            let arg = cmd
                .get_arguments()
                .find(|a| a.get_env().is_some_and(|e| e == *name))
                .unwrap_or_else(|| panic!("missing env arg {name}"));
            assert!(
                arg.is_hide_env_values_set(),
                "{name} must set hide_env_values so --help cannot print a live secret"
            );
            assert!(
                help.contains(name),
                "{name} should still be documented in --help"
            );
        }
    }

    fn parse_cli_only(args: &[&str]) -> Config {
        use clap::{CommandFactory, FromArgMatches};
        let matches = Config::command()
            .mut_args(|a| a.env(None::<&str>))
            .try_get_matches_from(args)
            .unwrap();
        Config::from_arg_matches(&matches).unwrap()
    }

    #[test]
    fn migrate_flag_supports_false_on_cli() {
        let default = parse_cli_only(&["ops-brain", "--database-url", "postgres://x"]);
        assert!(default.migrate);

        let bare = parse_cli_only(&["ops-brain", "--database-url", "postgres://x", "--migrate"]);
        assert!(bare.migrate);

        let eq_false = parse_cli_only(&[
            "ops-brain",
            "--database-url",
            "postgres://x",
            "--migrate=false",
        ]);
        assert!(!eq_false.migrate);

        let space_false = parse_cli_only(&[
            "ops-brain",
            "--database-url",
            "postgres://x",
            "--migrate",
            "false",
        ]);
        assert!(!space_false.migrate);

        let eq_true = parse_cli_only(&[
            "ops-brain",
            "--database-url",
            "postgres://x",
            "--migrate=true",
        ]);
        assert!(eq_true.migrate);
    }
}
