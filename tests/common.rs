//! Shared test utilities for integration tests.
//!
//! Requires a running PostgreSQL instance. Prefers OPS_BRAIN_TEST_DATABASE_URL,
//! falling back to DATABASE_URL or the local default test database. Refuses any
//! database whose name does not end in `_test` and deliberately does not load
//! `.env`, so a developer's non-test database is never mutated by `cargo test`.
//!
//! Isolation model: each test uses UUID-based unique slugs/names to avoid
//! conflicts. Tests clean up their own data on success. If a test panics,
//! orphaned rows are harmless (unique IDs) but accumulate.
//!
//! Run: OPS_BRAIN_TEST_DATABASE_URL=postgres://ops_brain:ops_brain@localhost:5432/ops_brain_test cargo test

use sqlx::postgres::PgConnectOptions;
use sqlx::PgPool;

fn parse_test_database_options(url: &str) -> PgConnectOptions {
    let opts: PgConnectOptions = url
        .parse()
        .expect("Invalid OPS_BRAIN_TEST_DATABASE_URL / DATABASE_URL");
    let db_name = opts.get_database().unwrap_or("");
    assert!(
        db_name.ends_with("_test"),
        "Refusing to run integration tests against non-test database '{db_name}'. \
         Point OPS_BRAIN_TEST_DATABASE_URL (or DATABASE_URL) at a database whose name ends in '_test'."
    );
    opts
}

/// Create a test database pool.
///
/// Prefers OPS_BRAIN_TEST_DATABASE_URL, then DATABASE_URL, then the local
/// `ops_brain_test` default. Never reads `.env`.
pub async fn test_pool() -> PgPool {
    let url = std::env::var("OPS_BRAIN_TEST_DATABASE_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("DATABASE_URL").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "postgres://ops_brain:ops_brain@localhost:5432/ops_brain_test".into());

    let opts = parse_test_database_options(&url);

    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect_with(opts)
        .await
        .expect("Failed to connect to test database");

    // Run migrations
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}
