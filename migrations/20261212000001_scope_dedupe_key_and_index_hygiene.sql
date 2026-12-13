-- Scope machine dedupe keys per producer and recipient on open action handoffs
-- only, and clean up two unused indexes on handoffs.
--
-- 1. Dedupe index: the prior index on (dedupe_key, LOWER(to_agent)) omitted
--    from_agent and category. Two producers sharing a recipient and a generic
--    key collided (suppressing the second producer's alert and returning the
--    first producer's row metadata to a create-only token), and a notify row
--    carrying a dedupe_key (which is never completed and ages out of normal
--    views after 7 days) permanently black-holed subsequent action alerts
--    under the same key.
--
--    Adding LOWER(from_agent) to the unique key and restricting the partial
--    predicate to category = 'action' strictly weakens the uniqueness
--    constraint relative to the previous index, so existing rows cannot
--    conflict on upgrade.
--
-- 2. Index hygiene: idx_handoffs_to_agent is case-sensitive and unused by
--    LOWER(to_agent) queries; idx_handoffs_embedding (HNSW) has been dead
--    weight since embeddings were retired in v8.0.0. Replace them with a
--    partial open-queue index and a timeline index matching the actual
--    operational and reader queries.

DROP INDEX IF EXISTS idx_handoffs_dedupe_key_open;

CREATE UNIQUE INDEX idx_handoffs_dedupe_key_open
    ON handoffs (LOWER(from_agent), dedupe_key, LOWER(to_agent))
    WHERE dedupe_key IS NOT NULL
      AND category = 'action'
      AND status IN ('pending', 'accepted');

DROP INDEX IF EXISTS idx_handoffs_to_agent;
DROP INDEX IF EXISTS idx_handoffs_embedding;

CREATE INDEX idx_handoffs_open_queue
    ON handoffs (LOWER(to_agent), created_at DESC)
    WHERE status IN ('pending', 'accepted');

CREATE INDEX idx_handoffs_timeline
    ON handoffs (created_at DESC, id DESC);
