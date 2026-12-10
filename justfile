# ops-brain development commands

# Default: show available commands
default:
    @just --list

# Build in debug mode
build:
    cargo build

# Build in release mode
release:
    cargo build --release

# Run with stdio transport (local dev)
run:
    cargo run

# Run with auto-reload on changes
watch:
    watchexec -r -e rs,sql -- cargo run

# Start local PostgreSQL for development and provision ops_brain_test
db-up:
    docker compose up -d --wait postgres
    docker compose exec -T postgres psql -U ops_brain -d postgres -tc "SELECT 1 FROM pg_database WHERE datname = 'ops_brain_test'" | grep -q 1 || docker compose exec -T postgres createdb -U ops_brain ops_brain_test
    docker compose exec -T postgres psql -U ops_brain -d ops_brain_test -c "CREATE EXTENSION IF NOT EXISTS vector;"
    @echo "PostgreSQL ready at localhost:5432 (ops_brain + ops_brain_test)"

# Stop local PostgreSQL
db-down:
    docker compose down

# Connect to local database
db-shell:
    docker compose exec postgres psql -U ops_brain -d ops_brain

# Run tests (unit only, no DB required)
test:
    cargo test --lib

# Run all tests including integration (requires PostgreSQL ops_brain_test)
test-all:
    OPS_BRAIN_TEST_DATABASE_URL="${OPS_BRAIN_TEST_DATABASE_URL:-postgres://ops_brain:ops_brain@localhost:5432/ops_brain_test}" cargo test

# Run clippy
lint:
    cargo clippy --all-targets -- -D warnings

# Format code (mutating)
fmt:
    cargo fmt --all

# Check formatting (read-only)
fmt-check:
    cargo fmt --all -- --check

# Run public-repo string guards and script/client tests (no DB required)
guard:
    python3 .github/scripts/fleet_string_guard.py
    python3 .github/scripts/test_fleet_string_guard.py
    python3 .github/scripts/test_public_text_guard.py
    python3 scripts/test-client-tools.py
    scripts/test-operator-notify.sh

# Clean build artifacts
clean:
    cargo clean

# Full read-only check: format check, clippy, unit tests, and guard/script suites
check: fmt-check lint test guard

# Count lines of code
loc:
    tokei
