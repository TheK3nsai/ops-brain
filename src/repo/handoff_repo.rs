use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::models::handoff::Handoff;

/// Compile-time column list macro so static queries can use `concat!` without
/// heap allocation or `AssertSqlSafe`.
macro_rules! handoff_cols {
    () => {
        "id, from_agent, to_agent, status, accepted_by, priority, category, title, body, context, \
         in_reply_to, commit_hash, origin, dedupe_key, repeat_count, created_at, updated_at"
    };
}
pub(crate) use handoff_cols;

/// Explicit column list for `Handoff` reads: the model's fields exactly. It
/// leaves out `search_vector` and the legacy `embedding`, `merge_commit` and
/// `merged_at` columns, so none of them cross the wire on a read. Writes keep
/// `RETURNING *`; `FromRow` ignores the extra columns.
pub const HANDOFF_COLS: &str = handoff_cols!();

/// How long a notify-class handoff stays visible in operational queries
/// (list_handoffs, check_in) before being filtered out at read time. The row
/// itself is preserved for audit and search history.
pub const NOTIFY_TTL_DAYS: i32 = 7;

pub async fn get_handoff(pool: &PgPool, id: Uuid) -> Result<Option<Handoff>, sqlx::Error> {
    sqlx::query_as::<_, Handoff>(concat!(
        "SELECT ",
        handoff_cols!(),
        " FROM handoffs WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
}

/// Compact metadata for a direct reply under a handoff, surfaced on
/// `get_handoff` so callers see pre-triage notes, blockers, and superseding
/// replies without extra round trips.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct ReplySummary {
    pub id: Uuid,
    pub from_agent: String,
    pub to_agent: Option<String>,
    pub status: String,
    pub category: String,
    pub priority: String,
    pub title: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Direct replies to `parent_id`, returning up to `limit` newest replies in
/// chronological (oldest-first) order, filtered in SQL by `party` so
/// restricted tokens never see or count out-of-boundary replies. Unlike
/// operational queue queries, thread replies do not age out after 7 days.
/// Pass `cap + 1` to detect whether older replies were omitted.
pub async fn list_direct_replies(
    pool: &PgPool,
    parent_id: Uuid,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<ReplySummary>, sqlx::Error> {
    let scope = super::party_clause(2, "");
    // Static SQL template: only `party_clause` ($2) is interpolated; all values bind.
    let sql = format!(
        "SELECT id, from_agent, to_agent, status, category, priority, title, created_at
           FROM (
               SELECT id, from_agent, to_agent, status, category, priority, title, created_at
                 FROM handoffs
                WHERE in_reply_to = $1 AND {scope}
                ORDER BY created_at DESC, id DESC
                LIMIT $3
           ) recent
          ORDER BY created_at ASC, id ASC"
    );
    sqlx::query_as::<_, ReplySummary>(AssertSqlSafe(sql))
        .bind(parent_id)
        .bind(party)
        .bind(limit)
        .fetch_all(pool)
        .await
}

/// Visible conversation thread containing `id`: walk `in_reply_to` up to the
/// highest contiguous visible ancestor, then collect all contiguous visible
/// descendants. Every recursive step enforces `party_clause` so a restricted
/// token cannot traverse through or infer hidden rows.
///
/// Returns up to `limit` newest messages in chronological (oldest-first) order.
/// Pass `cap + 1` to detect whether earlier messages were omitted.
pub async fn get_visible_thread(
    pool: &PgPool,
    id: Uuid,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    let scope_self = super::party_clause(2, "");
    let scope_h = super::party_clause(2, "h.");
    // Static SQL template: only `HANDOFF_COLS` and `party_clause` ($2) are
    // interpolated; all caller values bind.
    let sql = format!(
        "WITH RECURSIVE up AS (
             SELECT id, in_reply_to, 0 AS depth
               FROM handoffs
              WHERE id = $1 AND {scope_self}
             UNION ALL
             SELECT h.id, h.in_reply_to, up.depth + 1
               FROM handoffs h
               JOIN up ON h.id = up.in_reply_to
              WHERE up.depth < 1000 AND {scope_h}
         ),
         down AS (
             SELECT root.id, 0 AS depth
               FROM (SELECT id FROM up ORDER BY depth DESC LIMIT 1) root
             UNION ALL
             SELECT h.id, down.depth + 1
               FROM handoffs h
               JOIN down ON h.in_reply_to = down.id
              WHERE down.depth < 1000 AND {scope_h}
         )
         SELECT {HANDOFF_COLS}
           FROM (
               SELECT {HANDOFF_COLS}
                 FROM handoffs
                WHERE id IN (SELECT id FROM down) AND {scope_self}
                ORDER BY created_at DESC, id DESC
                LIMIT $3
           ) recent
          ORDER BY created_at ASC, id ASC"
    );
    sqlx::query_as::<_, Handoff>(AssertSqlSafe(sql))
        .bind(id)
        .bind(party)
        .bind(limit)
        .fetch_all(pool)
        .await
}

const INSERT_HANDOFF: &str =
    "INSERT INTO handoffs (id, from_agent, to_agent, priority, category, title, body, context, in_reply_to)
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
     RETURNING *";

/// The caller-supplied fields of a new agent-filed handoff.
pub struct NewHandoff<'a> {
    pub from_agent: &'a str,
    pub to_agent: Option<&'a str>,
    pub priority: &'a str,
    pub category: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub context: Option<&'a serde_json::Value>,
    pub in_reply_to: Option<Uuid>,
}

fn insert_handoff<'q>(
    new: &NewHandoff<'q>,
) -> sqlx::query::QueryAs<'q, sqlx::Postgres, Handoff, sqlx::postgres::PgArguments> {
    sqlx::query_as::<_, Handoff>(INSERT_HANDOFF)
        .bind(Uuid::now_v7())
        .bind(new.from_agent)
        .bind(new.to_agent)
        .bind(new.priority)
        .bind(new.category)
        .bind(new.title)
        .bind(new.body)
        .bind(new.context)
        .bind(new.in_reply_to)
}

pub async fn create_handoff_from(
    pool: &PgPool,
    new: &NewHandoff<'_>,
) -> Result<Handoff, sqlx::Error> {
    insert_handoff(new).fetch_one(pool).await
}

#[allow(clippy::too_many_arguments)]
pub async fn create_handoff(
    pool: &PgPool,
    from_agent: &str,
    to_agent: Option<&str>,
    priority: &str,
    category: &str,
    title: &str,
    body: &str,
    context: Option<&serde_json::Value>,
    in_reply_to: Option<Uuid>,
) -> Result<Handoff, sqlx::Error> {
    create_handoff_from(
        pool,
        &NewHandoff {
            from_agent,
            to_agent,
            priority,
            category,
            title,
            body,
            context,
            in_reply_to,
        },
    )
    .await
}

/// File a reply and complete its parent in one transaction: the reply that
/// reports the work and the close of the work it reports commit together.
///
/// The parent closes only when it is still open and `new.from_agent` is the
/// agent it was addressed to or accepted by, so a sender following up on its
/// own thread cannot close the recipient's open work with a stray flag. When
/// the parent does not close, the reply is still filed and the second value
/// is `None`; the caller reports why.
pub async fn create_reply_completing_parent(
    pool: &PgPool,
    new: &NewHandoff<'_>,
    parent: Uuid,
    commit_hash: Option<&str>,
) -> Result<(Handoff, Option<Handoff>), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let reply = insert_handoff(new).fetch_one(&mut *tx).await?;
    let closed = sqlx::query_as::<_, Handoff>(
        "UPDATE handoffs
            SET status = 'completed',
                commit_hash = COALESCE($2, commit_hash),
                updated_at = now()
          WHERE id = $1 AND status IN ('pending', 'accepted')
            AND (LOWER(to_agent) = LOWER($3) OR LOWER(accepted_by) = LOWER($3))
          RETURNING *",
    )
    .bind(parent)
    .bind(commit_hash)
    .bind(new.from_agent)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((reply, closed))
}

/// Insert a machine-filed handoff (`origin = 'machine'`), idempotent on
/// `(from_agent, dedupe_key, recipient)` against OPEN `action` rows: if a
/// pending/accepted action handoff from the same producer to the same agent
/// already holds the key, the insert collapses into a bump of that row's
/// `repeat_count` + `updated_at` and returns it unchanged otherwise. A
/// different producer or recipient inserts independently, and `notify` rows
/// never suppress `action` filings.
///
/// The ON CONFLICT clause must stay in sync with the partial unique index
/// `idx_handoffs_dedupe_key_open` (see migration 20261212000001).
#[allow(clippy::too_many_arguments)]
pub async fn create_machine_handoff(
    pool: &PgPool,
    from_agent: &str,
    to_agent: &str,
    priority: &str,
    category: &str,
    title: &str,
    body: &str,
    context: Option<&serde_json::Value>,
    dedupe_key: Option<&str>,
) -> Result<Handoff, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query_as::<_, Handoff>(
        "INSERT INTO handoffs (id, from_agent, to_agent, priority, category, title, body,
                               context, origin, dedupe_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'machine', $9)
         ON CONFLICT (LOWER(from_agent), dedupe_key, LOWER(to_agent))
            WHERE dedupe_key IS NOT NULL AND category = 'action' AND status IN ('pending', 'accepted')
         DO UPDATE SET repeat_count = handoffs.repeat_count + 1,
                       updated_at = now()
         RETURNING *",
    )
    .bind(id)
    .bind(from_agent)
    .bind(to_agent)
    .bind(priority)
    .bind(category)
    .bind(title)
    .bind(body)
    .bind(context)
    .bind(dedupe_key)
    .fetch_one(pool)
    .await
}

/// A handoff an agent files to itself and accepts is a lock record (e.g. a
/// row claim held across a pre-land window), not inbound work. It stays
/// readable through `list_handoffs`/`get_handoff`, but must not fill
/// `check_in`'s action page or spend a wake. Pending self-addressed rows are
/// left alone: a note-to-self that nobody has accepted is still work.
macro_rules! not_self_claim {
    () => {
        "NOT (status = 'accepted' AND to_agent IS NOT NULL \
         AND LOWER(from_agent) = LOWER(to_agent))"
    };
}
const NOT_SELF_CLAIM: &str = not_self_claim!();

/// Open action handoffs addressed to `agent`, for wake-shim polling.
/// `since` filters on `updated_at` (which `create_machine_handoff` bumps on
/// dedupe suppression, so a still-firing monitor re-surfaces past a cursor).
pub async fn list_pending_for_agent(
    pool: &PgPool,
    agent: &str,
    since: Option<chrono::DateTime<chrono::Utc>>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    // Exact case-insensitive match, NOT ILIKE: this query sits behind the
    // machine-token agent allowlist (an exact compare), and ILIKE's `_`
    // wildcard — legal in agent names — would over-match past that gate.
    if let Some(ts) = since {
        sqlx::query_as::<_, Handoff>(concat!(
            "SELECT ",
            handoff_cols!(),
            " FROM handoffs
              WHERE status IN ('pending', 'accepted')
                AND category = 'action'
                AND LOWER(to_agent) = LOWER($1)
                AND ",
            not_self_claim!(),
            " AND updated_at > $2 ORDER BY updated_at DESC LIMIT $3"
        ))
        .bind(agent)
        .bind(ts)
        .bind(limit)
        .fetch_all(pool)
        .await
    } else {
        sqlx::query_as::<_, Handoff>(concat!(
            "SELECT ",
            handoff_cols!(),
            " FROM handoffs
              WHERE status IN ('pending', 'accepted')
                AND category = 'action'
                AND LOWER(to_agent) = LOWER($1)
                AND ",
            not_self_claim!(),
            " ORDER BY updated_at DESC LIMIT $2"
        ))
        .bind(agent)
        .bind(limit)
        .fetch_all(pool)
        .await
    }
}

/// Atomically accept a pending handoff. The status precondition lives in
/// the UPDATE itself so two agents racing on the same handoff can't both
/// win — the loser gets `None` and must re-read to see who beat them.
pub async fn accept_handoff(pool: &PgPool, id: Uuid) -> Result<Option<Handoff>, sqlx::Error> {
    accept_handoff_as(pool, id, None).await
}

/// Authenticated callers pass their bound identity. Legacy repository callers
/// may omit it; addressed rows then belong to their recipient.
pub async fn accept_handoff_as(
    pool: &PgPool,
    id: Uuid,
    accepted_by: Option<&str>,
) -> Result<Option<Handoff>, sqlx::Error> {
    sqlx::query_as::<_, Handoff>(
        "UPDATE handoffs SET status = 'accepted',
                            accepted_by = COALESCE($2, to_agent), updated_at = now()
         WHERE id = $1 AND status = 'pending'
         RETURNING *",
    )
    .bind(id)
    .bind(accepted_by)
    .fetch_optional(pool)
    .await
}

/// Complete a handoff, optionally recording the commit hash of the work
/// that closed it. `commit_hash` is free-form; callers typically pass a
/// short or full git SHA, but any opaque identifier works.
///
/// Atomic: only open (pending/accepted) rows transition. `None` means the
/// row is missing or already terminal — callers re-read to report which.
/// (`merged` is a legacy terminal status: rows flipped by the removed
/// `mark_merged` tool keep it.)
pub async fn complete_handoff_with_commit(
    pool: &PgPool,
    id: Uuid,
    commit_hash: Option<&str>,
) -> Result<Option<Handoff>, sqlx::Error> {
    sqlx::query_as::<_, Handoff>(
        "UPDATE handoffs
            SET status = 'completed',
                commit_hash = COALESCE($2, commit_hash),
                updated_at = now()
          WHERE id = $1 AND status IN ('pending', 'accepted')
          RETURNING *",
    )
    .bind(id)
    .bind(commit_hash)
    .fetch_optional(pool)
    .await
}

/// The most open asks a completion's warning names before it says there are more.
pub const OPEN_ASKS_LISTED: usize = 5;

/// An ask the owner of a handoff filed under it and never closed.
#[derive(Debug, sqlx::FromRow)]
pub struct OpenAsk {
    pub id: Uuid,
    pub to_agent: String,
    pub title: String,
}

/// Open action replies to `parent` that its owner (the agent it was addressed
/// to or accepted by) filed while working it: "blocked on a human" and
/// sub-asks to other agents. Once the parent is completed nothing points the
/// owner back at them, so they sit in the other party's queue until someone
/// sweeps. Asks the owner filed to itself are its own queue and are left out,
/// as is `exclude` (the reply that is closing the parent right now).
///
/// Direct replies only: an ask filed under a reply to `parent` belongs to
/// that reply's completion, not this one. A family member that closes work
/// addressed to its base slug without accepting it is not recognised as the
/// owner, which costs the warning and nothing else.
///
/// Returns up to `OPEN_ASKS_LISTED + 1` rows, oldest first, so the caller can
/// tell a full list from a capped one.
pub async fn list_open_asks_under(
    pool: &PgPool,
    parent: &Handoff,
    exclude: Option<Uuid>,
    party: Option<&str>,
) -> Result<Vec<OpenAsk>, sqlx::Error> {
    let scope = super::party_clause(5, "");
    // Static SQL template: only `party_clause` (fixed $5 placeholder) and the
    // compile-time `OPEN_ASKS_LISTED` limit are interpolated; all values bind.
    let sql = format!(
        "SELECT id, to_agent, title FROM handoffs
          WHERE in_reply_to = $1
            AND status IN ('pending', 'accepted')
            AND category = 'action'
            AND (LOWER(from_agent) = LOWER($2) OR LOWER(from_agent) = LOWER($3))
            AND LOWER(to_agent) <> LOWER(from_agent)
            AND ($4::uuid IS NULL OR id <> $4)
            AND {scope}
          ORDER BY created_at, id
          LIMIT {}",
        OPEN_ASKS_LISTED + 1
    );
    sqlx::query_as::<_, OpenAsk>(AssertSqlSafe(sql))
        .bind(parent.id)
        .bind(parent.to_agent.as_deref())
        .bind(parent.accepted_by.as_deref())
        .bind(exclude)
        .bind(party)
        .fetch_all(pool)
        .await
}

/// How the status column is constrained in `list_handoffs_filtered`.
#[derive(Clone, Copy)]
enum StatusFilter<'a> {
    /// No status constraint (list_handoffs with no status filter).
    Any,
    /// Exactly one status (`status = $n`, bound).
    Exact(&'a str),
    /// The open set — pending + accepted (list_open_handoffs).
    Open,
}

/// Shared builder behind `list_handoffs` and `list_open_handoffs`. The only
/// axes that differ between the public entry points are how the status column
/// is constrained (`status_filter`) and whether unaddressed rows join the
/// recipient's queue (`include_broadcast`); agent/category filtering, the
/// notify-TTL read-time pruning clause, ordering, and the limit are identical.
/// Keeping this in one place means the NOTIFY_TTL pruning lives in exactly one
/// spot.
///
/// `include_broadcast` only matters alongside a `to_agent` filter: it widens
/// that filter to also match rows with no recipient, excluding the agent's own.
/// Only notify handoffs can be filed without a recipient, so only `check_in`'s
/// notification page opts in. `list_handoffs`' explicit `to_agent` filter stays
/// literal, and `list_pending_for_agent` (wake shims) never matches a
/// broadcast, so an announcement cannot wake every host.
#[allow(clippy::too_many_arguments)]
async fn list_handoffs_filtered(
    pool: &PgPool,
    status_filter: StatusFilter<'_>,
    to_agent: Option<&str>,
    from_agent: Option<&str>,
    category: Option<&str>,
    include_notify: bool,
    include_broadcast: bool,
    exclude_self_claims: bool,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    let mut query = format!("SELECT {HANDOFF_COLS} FROM handoffs");
    let mut conditions: Vec<String> = Vec::new();
    let mut param_idx = 1u32;

    match status_filter {
        StatusFilter::Any => {}
        StatusFilter::Exact(_) => {
            conditions.push(format!("status = ${param_idx}"));
            param_idx += 1;
        }
        StatusFilter::Open => {
            conditions.push("status IN ('pending', 'accepted')".to_string());
        }
    }

    // Exact case-insensitive agent matching, NOT ILIKE: `_` is legal in
    // agent names and ILIKE treats it as a single-char wildcard (same
    // reasoning as list_pending_for_agent).
    if to_agent.is_some() {
        if include_broadcast {
            // Broadcasts go to everyone except the sender.
            conditions.push(format!(
                "(LOWER(to_agent) = LOWER(${param_idx}) \
                 OR (to_agent IS NULL AND LOWER(from_agent) <> LOWER(${param_idx})))"
            ));
        } else {
            conditions.push(format!("LOWER(to_agent) = LOWER(${param_idx})"));
        }
        param_idx += 1;
    }
    if from_agent.is_some() {
        conditions.push(format!("LOWER(from_agent) = LOWER(${param_idx})"));
        param_idx += 1;
    }
    if category.is_some() {
        // Explicit category filter wins; include_notify is ignored.
        conditions.push(format!("category = ${param_idx}"));
        param_idx += 1;
    } else if !include_notify {
        // Default: action queue only.
        conditions.push("category = 'action'".to_string());
    }

    if exclude_self_claims {
        conditions.push(NOT_SELF_CLAIM.to_string());
    }
    if party.is_some() {
        conditions.push(super::party_clause(param_idx, ""));
        param_idx += 1;
    }

    // Read-time pruning: stale notify rows never resurface in operational
    // queries. The row stays in the table; it just stops being noise. This is
    // the single source of the NOTIFY_TTL clause.
    conditions.push(format!(
        "(category = 'action' OR created_at > now() - interval '{NOTIFY_TTL_DAYS} days')"
    ));

    query.push_str(" WHERE ");
    query.push_str(&conditions.join(" AND "));
    query.push_str(" ORDER BY created_at DESC");
    query.push_str(&format!(" LIMIT ${param_idx}"));

    // Static SQL fragments + numeric $N placeholders only; every caller value
    // is bound below.
    let mut q = sqlx::query_as::<_, Handoff>(AssertSqlSafe(query));
    if let StatusFilter::Exact(s) = status_filter {
        q = q.bind(s);
    }
    if let Some(v) = to_agent {
        q = q.bind(v);
    }
    if let Some(v) = from_agent {
        q = q.bind(v);
    }
    if let Some(v) = category {
        q = q.bind(v);
    }
    if let Some(v) = party {
        q = q.bind(v);
    }
    q = q.bind(limit);

    q.fetch_all(pool).await
}

#[allow(clippy::too_many_arguments)]
pub async fn list_handoffs(
    pool: &PgPool,
    status: Option<&str>,
    to_agent: Option<&str>,
    from_agent: Option<&str>,
    category: Option<&str>,
    include_notify: bool,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    let status_filter = match status {
        Some("open") => StatusFilter::Open,
        Some(s) => StatusFilter::Exact(s),
        None => StatusFilter::Any,
    };
    list_handoffs_filtered(
        pool,
        status_filter,
        to_agent,
        from_agent,
        category,
        include_notify,
        false,
        false,
        party,
        limit,
    )
    .await
}

/// Open (pending + accepted) handoffs. `include_broadcast` widens a `to_agent`
/// filter to also pick up unaddressed rows — see `list_handoffs_filtered`.
/// `exclude_self_claims` drops accepted self-addressed rows (`NOT_SELF_CLAIM`).
#[allow(clippy::too_many_arguments)]
pub async fn list_open_handoffs(
    pool: &PgPool,
    to_agent: Option<&str>,
    from_agent: Option<&str>,
    category: Option<&str>,
    include_notify: bool,
    include_broadcast: bool,
    exclude_self_claims: bool,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    list_handoffs_filtered(
        pool,
        StatusFilter::Open,
        to_agent,
        from_agent,
        category,
        include_notify,
        include_broadcast,
        exclude_self_claims,
        party,
        limit,
    )
    .await
}

/// The accepted self-addressed action handoffs `agent` holds — the rows
/// `NOT_SELF_CLAIM` keeps out of `check_in`'s action page — as a count plus the
/// age of the oldest, so a forgotten lock reads as forgotten without costing a
/// page slot. Runs after the page query, so a claim accepted in between can
/// show up in both; benign and self-healing.
pub struct SelfClaims {
    pub count: i64,
    pub oldest_age_days: Option<i64>,
}

pub async fn count_self_claims(pool: &PgPool, agent: &str) -> Result<SelfClaims, sqlx::Error> {
    let row: (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*),
                (EXTRACT(EPOCH FROM now() - min(created_at)) / 86400)::bigint
           FROM handoffs
          WHERE status = 'accepted' AND category = 'action'
            AND LOWER(to_agent) = LOWER($1)
            AND LOWER(from_agent) = LOWER($1)",
    )
    .bind(agent)
    .fetch_one(pool)
    .await?;
    Ok(SelfClaims {
        count: row.0,
        oldest_age_days: row.1,
    })
}

/// One open action handoff, projected for the briefing's operator view.
///
/// Deliberately not a `Handoff`: the briefing renders one line per row and
/// never reads `body` or `context`, which at fleet scale would pull megabytes
/// across the wire to be dropped. The two boolean columns are computed in SQL
/// so the case-insensitive agent comparisons use the same `LOWER() = LOWER()`
/// idiom as every other agent filter in this module.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OpenActionBrief {
    pub id: Uuid,
    pub from_agent: String,
    pub to_agent: Option<String>,
    pub accepted_by: Option<String>,
    pub status: String,
    pub priority: String,
    pub title: String,
    pub origin: String,
    pub repeat_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Addressed to the operator slug passed to the query.
    pub is_operator: bool,
    /// Sender and recipient are the same agent — a self-addressed coordination
    /// claim, not work waiting on anybody else.
    pub is_self_addressed: bool,
}

/// Every open (pending + accepted) action handoff, oldest first, projected for
/// the briefing. Uncapped on purpose: the briefing derives true totals and
/// per-recipient counts from this single snapshot, so header counts and
/// per-recipient totals can never disagree and no `LIMIT` turns a total into a
/// page length. The projection is small enough (no body, no context, no
/// vectors) that the whole open set is cheap. `id` breaks ties on `created_at`
/// so a briefing of an unchanged bus renders identically twice — UUIDv7 is
/// time-ordered, so it sorts the way the timestamp would.
pub async fn list_open_action_briefs(
    pool: &PgPool,
    operator: &str,
) -> Result<Vec<OpenActionBrief>, sqlx::Error> {
    // Exact case-insensitive matching, NOT ILIKE: `_` is legal in agent names
    // and ILIKE would treat it as a wildcard (same reasoning as
    // list_pending_for_agent).
    sqlx::query_as::<_, OpenActionBrief>(
        "SELECT id, from_agent, to_agent, accepted_by, status, priority, title, origin,
                repeat_count, created_at,
                COALESCE(LOWER(COALESCE(to_agent, CASE WHEN status = 'accepted'
                    THEN accepted_by END)) = LOWER($1), false) AS is_operator,
                (to_agent IS NOT NULL AND LOWER(to_agent) = LOWER(from_agent))
                    AS is_self_addressed
           FROM handoffs
          WHERE category = 'action' AND status IN ('pending', 'accepted')
          ORDER BY created_at ASC, id ASC",
    )
    .bind(operator)
    .fetch_all(pool)
    .await
}

/// Has any handoff ever named `agent` as sender or recipient? The briefing
/// uses it to tell an empty operator queue from a misspelled operator slug.
pub async fn agent_seen(pool: &PgPool, agent: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
            SELECT 1 FROM handoffs
             WHERE LOWER(from_agent) = LOWER($1) OR LOWER(to_agent) = LOWER($1)
         )",
    )
    .bind(agent)
    .fetch_one(pool)
    .await
}

/// Hard delete that leaves an `audit_log` tombstone. One statement, so the
/// delete and its audit row commit or fail together. `actor` is the caller's
/// bound agent; `None` means the main bearer or stdio.
pub async fn delete_handoff(
    pool: &PgPool,
    id: Uuid,
    actor: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "WITH d AS (DELETE FROM handoffs WHERE id = $1
                    RETURNING id, from_agent, to_agent, title, status)
         INSERT INTO audit_log (id, tool_name, entity_type, entity_id, action, detail)
         SELECT $2, 'delete_handoff', 'handoff', d.id, 'deleted',
                jsonb_build_object('actor', $3::text, 'from_agent', d.from_agent,
                                   'to_agent', d.to_agent, 'title', d.title,
                                   'status', d.status)
           FROM d",
    )
    .bind(id)
    .bind(Uuid::now_v7())
    .bind(actor)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// The most recent handoffs of every status and category, newest first.
/// `search_bus` browses with this; unlike `list_handoffs` it does not age out
/// old notifications, because a search is how history is found.
pub async fn list_recent_handoffs(
    pool: &PgPool,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    let scope = super::party_clause(2, "");
    // Static SQL template: only `HANDOFF_COLS` and `party_clause` ($2) are
    // interpolated; all values bind.
    let sql = format!(
        "SELECT {HANDOFF_COLS} FROM handoffs
          WHERE {scope}
          ORDER BY created_at DESC, id DESC
          LIMIT $1"
    );
    sqlx::query_as::<_, Handoff>(AssertSqlSafe(sql))
        .bind(limit)
        .bind(party)
        .fetch_all(pool)
        .await
}

/// Ranked full-text search over handoff titles and bodies. Every word must
/// match first; when that finds nothing and the query has several plain
/// words, any word may match. A query that uses web-search operators (a
/// quoted phrase, `or`, `-word`) says what it means and is never loosened:
/// the any-word form would return the very rows `-word` excluded.
pub async fn search_handoffs(
    pool: &PgPool,
    query: &str,
    party: Option<&str>,
    limit: i64,
) -> Result<Vec<Handoff>, sqlx::Error> {
    let scope = super::party_clause(3, "");
    let run = |text: String| {
        // Static SQL template: only `HANDOFF_COLS` and `party_clause` ($3) are
        // interpolated; search text, limit and party all bind.
        let sql = format!(
            "SELECT {HANDOFF_COLS} FROM handoffs
              WHERE search_vector @@ websearch_to_tsquery('english', $1) AND {scope}
              ORDER BY ts_rank(search_vector, websearch_to_tsquery('english', $1)) DESC, created_at DESC
              LIMIT $2"
        );
        async move {
            sqlx::query_as::<_, Handoff>(AssertSqlSafe(sql))
                .bind(text)
                .bind(limit)
                .bind(party)
                .fetch_all(pool)
                .await
        }
    };
    let all_words = run(query.to_string()).await?;
    let has_operators = query.contains('"')
        || query
            .split_whitespace()
            .any(|w| w.starts_with('-') || w.eq_ignore_ascii_case("or"));
    if !all_words.is_empty() || has_operators {
        return Ok(all_words);
    }
    match super::build_or_tsquery_text(query) {
        Some(any_word) => run(any_word).await,
        None => Ok(all_words),
    }
}
