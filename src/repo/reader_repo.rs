//! Read-only queries behind the bus reader (`src/reader`).
//!
//! Operator view. None of these take a `Visibility` party, because the reader
//! shows the whole bus to the person who runs it. Never call them from a path
//! a restricted token can reach.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use super::handoff_repo::handoff_cols;
use crate::models::handoff::Handoff;

/// A handoff without its body or context: one line in a list.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct HandoffLine {
    pub id: Uuid,
    pub from_agent: String,
    pub to_agent: Option<String>,
    pub status: String,
    pub accepted_by: Option<String>,
    pub priority: String,
    pub category: String,
    pub title: String,
    pub origin: String,
    pub repeat_count: i32,
    pub created_at: DateTime<Utc>,
}

/// Where a page ended: the sort key of its last row. Both halves are needed,
/// because two rows can share a timestamp and a cursor on the time alone
/// would skip the second of them.
pub type Cursor = (DateTime<Utc>, Uuid);

/// Every handoff of every status and category, newest first, without bodies.
/// `before` is the `(created_at, id)` of the last row on the previous page.
pub async fn list_lines(
    pool: &PgPool,
    before: Option<Cursor>,
    limit: i64,
) -> Result<Vec<HandoffLine>, sqlx::Error> {
    sqlx::query_as::<_, HandoffLine>(
        "SELECT id, from_agent, to_agent, status, accepted_by, priority, category, title,
                origin, repeat_count, created_at
           FROM handoffs
          WHERE ($1::timestamptz IS NULL OR (created_at, id) < ($1, $2::uuid))
          ORDER BY created_at DESC, id DESC
          LIMIT $3",
    )
    .bind(before.map(|c| c.0))
    .bind(before.map(|c| c.1))
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// Most messages one thread page will fetch and render. Keeping one page at
/// 100 messages bounds worst-case raw-body memory inside a 128 MB container;
/// longer threads paginate with `?after=` and open directly on the page holding
/// a requested message permalink.
pub const THREAD_CAP: usize = 100;

/// Lightweight metadata for one message in a thread, used to compute true
/// thread totals and choose the page window before fetching full bodies.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ThreadIndexRow {
    pub id: Uuid,
    pub title: String,
    pub status: String,
    pub category: String,
    pub created_at: DateTime<Utc>,
}

/// One page of a conversation thread, carrying true counts across the entire
/// thread even when it spans multiple pages.
#[derive(Debug, Clone)]
pub struct ThreadPage {
    pub root_id: Uuid,
    pub root_title: String,
    pub root_created_at: DateTime<Utc>,
    pub last_created_at: DateTime<Utc>,
    pub total: usize,
    pub open: usize,
    /// 1-based ordinal of `messages[0]` within the full thread.
    pub start_index: usize,
    pub messages: Vec<Handoff>,
    /// True when earlier messages precede this page.
    pub has_earlier: bool,
    /// Cursor for the earlier page, or `None` when the earlier page is page 1.
    pub earlier_after: Option<Cursor>,
    /// Cursor for the next page when later messages follow this page.
    pub next_after: Option<Cursor>,
}

/// Pure window selection over a thread's sorted `(created_at, id)` index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadWindow {
    pub start: usize,
    pub end: usize,
    pub has_earlier: bool,
    pub earlier_after: Option<Cursor>,
    pub next_after: Option<Cursor>,
}

pub fn select_thread_window(
    entries: &[ThreadIndexRow],
    target_id: Uuid,
    after: Option<Cursor>,
    page_size: usize,
) -> ThreadWindow {
    let page_size = page_size.max(1);
    let len = entries.len();
    if len == 0 {
        return ThreadWindow {
            start: 0,
            end: 0,
            has_earlier: false,
            earlier_after: None,
            next_after: None,
        };
    }
    let start = match after {
        Some((ts, cursor_id)) => {
            let pos = entries.partition_point(|e| (e.created_at, e.id) <= (ts, cursor_id));
            if pos >= len {
                len.saturating_sub(page_size)
            } else {
                pos
            }
        }
        None => match entries.iter().position(|e| e.id == target_id) {
            Some(pos) if pos >= page_size => (pos / page_size) * page_size,
            _ => 0,
        },
    };
    let end = (start + page_size).min(len);
    let has_earlier = start > 0;
    let earlier_after = if start > page_size {
        let prev = &entries[start - page_size - 1];
        Some((prev.created_at, prev.id))
    } else {
        None
    };
    let next_after = if end < len {
        let last = &entries[end - 1];
        Some((last.created_at, last.id))
    } else {
        None
    };
    ThreadWindow {
        start,
        end,
        has_earlier,
        earlier_after,
        next_after,
    }
}

/// Fetch one page of the thread `id` belongs to, resolving `after` or landing
/// on the page that contains `id` so `#m-<id>` permalinks always resolve.
/// Full bodies and context are fetched only for the selected page.
pub async fn get_thread_page(
    pool: &PgPool,
    id: Uuid,
    after: Option<Cursor>,
    page_size: usize,
) -> Result<Option<ThreadPage>, sqlx::Error> {
    let entries = sqlx::query_as::<_, ThreadIndexRow>(
        "WITH RECURSIVE up AS (
             SELECT id, in_reply_to, 0 AS depth FROM handoffs WHERE id = $1
             UNION ALL
             SELECT h.id, h.in_reply_to, up.depth + 1
               FROM handoffs h JOIN up ON h.id = up.in_reply_to
              WHERE up.depth < 1000
         ),
         down AS (
             SELECT root.id, 0 AS depth
               FROM (SELECT id FROM up ORDER BY depth DESC LIMIT 1) root
             UNION ALL
             SELECT h.id, down.depth + 1
               FROM handoffs h JOIN down ON h.in_reply_to = down.id
              WHERE down.depth < 1000
         )
         SELECT id, title, status, category, created_at
           FROM handoffs
          WHERE id IN (SELECT id FROM down)
          ORDER BY created_at ASC, id ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;

    if entries.is_empty() {
        return Ok(None);
    }

    let window = select_thread_window(&entries, id, after, page_size);
    let page_ids: Vec<Uuid> = entries[window.start..window.end]
        .iter()
        .map(|e| e.id)
        .collect();
    let messages = sqlx::query_as::<_, Handoff>(concat!(
        "SELECT ",
        handoff_cols!(),
        " FROM handoffs
          WHERE id = ANY($1)
          ORDER BY created_at ASC, id ASC"
    ))
    .bind(&page_ids)
    .fetch_all(pool)
    .await?;

    if messages.is_empty() {
        return Ok(None);
    }

    let root = &entries[0];
    let last = &entries[entries.len() - 1];
    let open = entries
        .iter()
        .filter(|e| e.category == "action" && matches!(e.status.as_str(), "pending" | "accepted"))
        .count();

    Ok(Some(ThreadPage {
        root_id: root.id,
        root_title: root.title.clone(),
        root_created_at: root.created_at,
        last_created_at: last.created_at,
        total: entries.len(),
        open,
        start_index: window.start + 1,
        messages,
        has_earlier: window.has_earlier,
        earlier_after: window.earlier_after,
        next_after: window.next_after,
    }))
}

/// The whole thread a handoff belongs to, oldest first: walk `in_reply_to` up
/// to the root, then collect every descendant of that root. Empty when `id`
/// does not exist. A reply whose parent was deleted has a NULL `in_reply_to`
/// (the foreign key sets it), so it is the root of its own thread.
pub async fn get_thread(pool: &PgPool, id: Uuid) -> Result<Vec<Handoff>, sqlx::Error> {
    sqlx::query_as::<_, Handoff>(concat!(
        "WITH RECURSIVE up AS (
             SELECT id, in_reply_to, 0 AS depth FROM handoffs WHERE id = $1
             UNION ALL
             SELECT h.id, h.in_reply_to, up.depth + 1
               FROM handoffs h JOIN up ON h.id = up.in_reply_to
              WHERE up.depth < 1000
         ),
         down AS (
             SELECT root.id, 0 AS depth
               FROM (SELECT id FROM up ORDER BY depth DESC LIMIT 1) root
             UNION ALL
             SELECT h.id, down.depth + 1
               FROM handoffs h JOIN down ON h.in_reply_to = down.id
              WHERE down.depth < 1000
         )
         SELECT ",
        handoff_cols!(),
        " FROM handoffs
          WHERE id IN (SELECT id FROM down)
          ORDER BY created_at ASC, id ASC
          LIMIT $2"
    ))
    .bind(id)
    .bind(THREAD_CAP as i64 + 1)
    .fetch_all(pool)
    .await
}

/// Opening slice of bodies for a few handoffs by id, for snippets on rows that
/// were listed without them. Bounded in SQL so a 100 KB body is not pulled
/// across the wire to render a 240-character preview.
pub async fn bodies(pool: &PgPool, ids: &[Uuid]) -> Result<Vec<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id, LEFT(body, 1024) FROM handoffs WHERE id = ANY($1)")
        .bind(ids)
        .fetch_all(pool)
        .await
}

/// One conversation: a root handoff and the replies under it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ThreadLine {
    pub root: Uuid,
    pub title: String,
    pub from_agent: String,
    pub to_agent: Option<String>,
    pub messages: i64,
    /// Action handoffs in the thread that are still pending or accepted.
    pub open: i64,
    pub last_at: DateTime<Utc>,
    pub senders: Vec<String>,
}

/// Threads with at least one reply, most recent activity first. `before` is
/// the `(last_at, root)` of the last row on the previous page.
///
/// The recursion labels every handoff with its root on each call. That is a
/// scan of the table, which is the right trade for a page one person opens.
pub async fn list_threads(
    pool: &PgPool,
    before: Option<Cursor>,
    limit: i64,
) -> Result<Vec<ThreadLine>, sqlx::Error> {
    sqlx::query_as::<_, ThreadLine>(
        "WITH RECURSIVE t AS (
             SELECT id, id AS root FROM handoffs WHERE in_reply_to IS NULL
             UNION ALL
             SELECT h.id, t.root FROM handoffs h JOIN t ON h.in_reply_to = t.id
         ),
         g AS (
             SELECT t.root,
                    count(*) AS messages,
                    count(*) FILTER (WHERE h.category = 'action'
                                       AND h.status IN ('pending', 'accepted')) AS open,
                    max(h.created_at) AS last_at,
                    array_agg(DISTINCT h.from_agent::text) AS senders
               FROM t JOIN handoffs h ON h.id = t.id
              GROUP BY t.root
             HAVING count(*) > 1
         )
         SELECT g.root, r.title, r.from_agent, r.to_agent, g.messages, g.open, g.last_at,
                g.senders
           FROM g JOIN handoffs r ON r.id = g.root
          WHERE ($1::timestamptz IS NULL OR (g.last_at, g.root) < ($1, $2::uuid))
          ORDER BY g.last_at DESC, g.root DESC
          LIMIT $3",
    )
    .bind(before.map(|c| c.0))
    .bind(before.map(|c| c.1))
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// One slug as the handoffs show it. There is no registry behind this: a slug
/// exists here because a handoff names it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AgentLine {
    /// Most recent spelling; slugs compare case-insensitively.
    pub name: String,
    pub filed: i64,
    pub received: i64,
    /// Open action handoffs addressed to this slug, leaving out the accepted
    /// self-addressed claims that are locks rather than work. An unaddressed
    /// action somebody accepted is not counted here, though the open-work page
    /// lists it under its acceptor; only rows older than v7.0.0 can be one.
    pub owes: i64,
    pub last_filed: Option<DateTime<Utc>>,
    /// Every handoff it filed came through the machine ingestion path. `None`
    /// when it has filed nothing.
    pub machine_only: Option<bool>,
}

/// Every slug on the bus in order of first appearance, so a slug keeps its
/// position (and the colour the reader derives from it) as others arrive.
pub async fn agent_roster(pool: &PgPool) -> Result<Vec<AgentLine>, sqlx::Error> {
    sqlx::query_as::<_, AgentLine>(
        "SELECT (array_agg(name ORDER BY created_at DESC))[1] AS name,
                count(*) FILTER (WHERE sent) AS filed,
                count(*) FILTER (WHERE NOT sent) AS received,
                count(*) FILTER (WHERE owed) AS owes,
                max(created_at) FILTER (WHERE sent) AS last_filed,
                bool_and(origin = 'machine') FILTER (WHERE sent) AS machine_only
           FROM (
                SELECT from_agent::text AS name, true AS sent, false AS owed,
                       created_at, origin
                  FROM handoffs
                UNION ALL
                SELECT to_agent::text, false,
                       category = 'action' AND status IN ('pending', 'accepted')
                         AND NOT (status = 'accepted'
                                  AND LOWER(to_agent) = LOWER(from_agent)),
                       created_at, origin
                  FROM handoffs
                 WHERE to_agent IS NOT NULL
           ) x
          GROUP BY LOWER(name)
          ORDER BY min(created_at) ASC, LOWER(name) ASC",
    )
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(secs: i64, n: u128) -> ThreadIndexRow {
        ThreadIndexRow {
            id: Uuid::from_u128(n),
            title: format!("msg {n}"),
            status: "completed".to_string(),
            category: "action".to_string(),
            created_at: DateTime::from_timestamp(secs, 0).unwrap(),
        }
    }

    #[test]
    fn thread_window_lands_on_permalink_and_paginates_both_directions() {
        let entries: Vec<ThreadIndexRow> = (1..=25)
            .map(|i| row(1_700_000_000 + i, i as u128))
            .collect();

        // First page from root.
        let p1 = select_thread_window(&entries, entries[0].id, None, 10);
        assert_eq!(
            (p1.start, p1.end, p1.has_earlier, p1.earlier_after),
            (0, 10, false, None)
        );
        assert_eq!(p1.next_after, Some((entries[9].created_at, entries[9].id)));

        // Second page via cursor.
        let p2 = select_thread_window(&entries, entries[0].id, p1.next_after, 10);
        assert_eq!(
            (p2.start, p2.end, p2.has_earlier, p2.earlier_after),
            (10, 20, true, None)
        );
        assert_eq!(
            p2.next_after,
            Some((entries[19].created_at, entries[19].id))
        );

        // Third page via cursor.
        let p3 = select_thread_window(&entries, entries[0].id, p2.next_after, 10);
        assert_eq!(
            (p3.start, p3.end, p3.has_earlier, p3.next_after),
            (20, 25, true, None)
        );
        assert_eq!(
            p3.earlier_after,
            Some((entries[9].created_at, entries[9].id))
        );

        // Direct permalink to message #23 (index 22) lands on page 3, containing it.
        let permalink = select_thread_window(&entries, entries[22].id, None, 10);
        assert_eq!((permalink.start, permalink.end), (20, 25));
        assert!(permalink.has_earlier);
        assert_eq!(
            permalink.earlier_after,
            Some((entries[9].created_at, entries[9].id))
        );

        // Cursor past the end clamps to the final page instead of empty.
        let past = select_thread_window(
            &entries,
            entries[0].id,
            Some((entries[24].created_at, entries[24].id)),
            10,
        );
        assert_eq!((past.start, past.end), (15, 25));
    }
}
