# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with
code in this repository.

## Workspace

Cargo workspace, Rust edition 2024, MSRV 1.94.1. CI runs with
`RUSTFLAGS=-Dwarnings`, so any warning fails the build — fix them, don't
`#[allow]` them away.

Common commands:

```bash
# build everything
cargo build

# clippy as CI runs it (note the workspace flag and exclusion)
cargo clippy --workspace --no-deps --exclude carbon-metrom-decoder

# run all tests
cargo test

# run a single test (from anywhere in the workspace)
cargo test -p metrom-metronome --test <file> -- <test_name>
# or for a #[tokio::test] inside a module
cargo test -p metrom-metronome <substring_of_test_name>

# run a service (services read a yaml config via CONFIG_PATH)
cd metronome && CONFIG_PATH=./.config.yaml cargo run
# RUST_LOG is honored (tracing's env filter)
```

Local Postgres for any service is provided via `docker-compose.yaml` at the
workspace root — one DB per service, on distinct localhost ports. Migrations are
managed with Diesel under `db/<service>/migrations/`.

Each service crate ships its own `.config.example.yaml`. Never commit a
`.config.yaml`; the gitignore excludes everything named `.config*` except the
example.

## Big-picture architecture

Three runnable services plus a constellation of supporting crates:

- **`metronome/`** — heart of the system. Polls the DB on a cron, indexes new
  campaigns, processes update events from data sources to compute per-account
  reward assignments, and on a separate cron snapshots assignments into a Merkle
  tree (leaves to IPFS/S3, root pushed on-chain).
- **`api/`** — `warp`-based HTTP API serving aggregated data over the same DB
  metronome writes to, augmented with subgraph data.
- **`points_distributor/`** separate service to run dynamic point campaigns
  based on position USD values.

Supporting crates: `commons/` (shared types + postgres FromSql/ToSql + general
utilities), `data_sources/` and the various `*_indexer/` crates (event ingestion
and provisioning), `chain_adapter_*` (chain abstractions for EVM/SVM/Aptos),
`resolver_*` (generic data resolution with in-house caching to resolve token
pricings/AMM pools/various protocol data and more), `points_*` and
`invites_api/`/`metrics_api/` for adjacent product surfaces.

### Reward-assignment pipeline (most likely thing you'll touch)

Lives entirely under `metronome/src/tasks/campaigns/process/`. Generic pipeline;
each campaign target (`amm_pool_liquidity/`, `liquity_v2/`, `aave_v3/`,
`gmx_v1_liquidity.rs`, `hold_fungible_asset.rs`, `odyssey.rs`, `empty.rs`)
constructs a `Distributor<T, PARTITIONS, P>` from `process/distributor.rs`,
which owns an `Assigner` (`process/distributor/assigner.rs`).

Per processing run, in order:

1. `process_distribution_period` derives the period to process from
   `(campaign.from, campaign.to, campaign.updated_at, to_timestamp)` and stores
   a time-fraction `dp.distributable_percentage` in ppm.
2. `process_distribution_modifier` dispatches on
   `campaign.specification.distribution`:
   - `Variable` → modifier = `1_000_000`.
   - `Kpi(..)` → bounded ≤ `1_000_000`.
   - `Fixed(..)` → either _shortens_ `campaign.to` (when remaining USD <
     required USD for the period) or returns a _>100% multiplier_ (when token
     price dropped or underlying target TVL increased and we need to hand out
     more tokens to keep the APR fixed).
3. `Assigner::new` computes the per-period `distributable_amount`, decrements
   `distributable.remaining` (via `checked_sub`), and stages an end-of-campaign
   sweep of any leftover `remaining` into the zero-address recovery slot.
4. `Distributor::distribute` is called per update event; either allocates to
   active positions or calls `Assigner::recover` for the period.
5. `save_processed_bundle` (`metronome/src/db/campaigns/process.rs`) persists
   assignments and updated campaign state in a single transaction.

### Persistence semantics that bite

Assignments are upserted with
`ON CONFLICT … DO UPDATE SET amount = assignments.amount + EXCLUDED.amount`.
Reprocessing a campaign **accumulates** into existing rows; it does not replace
them. Repair flows usually need to delete-and-rerun rather than patch in place.

The integrity invariant for any healthy
`(chain_type, chain_id, campaign_id, asset)` is
`SUM(assignments.amount) ≤ distributables.amount`. Violations are the residue of
past underflow bugs.
