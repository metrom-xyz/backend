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

**Verification is memory-heavy — avoid OOM.** `cargo clippy` over the full
workspace (or a big crate like `metronome`) can exhaust RAM and get OOM-killed
(exit 137). Prefer the lightest check that covers the change: `cargo check -p
<crate>` (skips clippy's lint passes) over clippy; clippy a single small crate
rather than `--workspace`; cap parallelism with `-j 2` (or `CARGO_BUILD_JOBS`)
when a heavy crate must compile. Keep full-workspace clippy for a final
pre-ship gate, not routine edits.

Local Postgres for any service is provided via `docker-compose.yaml` at the
workspace root — one DB per service, on distinct localhost ports. Migrations are
managed with Diesel under `db/<service>/migrations/`.

Each service crate ships its own `.config.example.yaml`. Never commit a
`.config.yaml`; the gitignore excludes everything named `.config*` except the
example.

## Commit conventions

Use Conventional Commits with a service-scoped prefix
(e.g. `feat(data-sources):`, `fix(resolver):`, `chore(metronome):`). Keep
subject lines short — ideally ≤ 60 characters and never beyond ~70. Skip the
body unless the change really needs context.

Never mention Claude, AI, or any tool name in commit messages, commit bodies,
PR descriptions, or co-authored-by trailers. Commits go in under the
maintainer's name only.

## Docker image tagging

Always tag service Docker images as `ghcr.io/metrom-xyz/<SERVICE_NAME>:v<CARGO_VERSION>`
(e.g. `ghcr.io/metrom-xyz/api:v2.91.0`, `ghcr.io/metrom-xyz/resolver:v2.88.0`).
The image tag is `v` + the crate's `Cargo.toml` `version` field. Service names
match the workflow `IMAGE_NAME` in `.github/workflows/<service>-docker.yml`.
This matches the git tag suffix (`<service>/v<X.Y.Z>`).

## Planning documents

Design plans, RFCs, milestone breakdowns, scratch notes and similar
working documents must NOT be committed to the repo. Keep them outside
the working tree (e.g. `/tmp`, a sibling directory, or your personal
notes) while iterating. Only durable, project-level documentation
(`CLAUDE.md`, top-level `README.md`, per-service config examples) belongs
in-tree.

## Code comments

Keep comments to the bare minimum. Code should be clear enough not to require
narration. Only add a comment when it carries information the code itself
cannot (hidden invariants, surprising trade-offs, references to issues or
specs, intentional `unimplemented!()` / `unsafe` reasoning). Never explain
what the code does — the code says that already. No banner comments, no
restating signatures, no "this function does X" headers.

## Logging

Inline as much context as possible directly into the log message string rather
than passing it as `tracing` span/field arguments. Prefer
`tracing::error!("No data source for dex {dex} on chain {chain_id}; campaign
{campaign_id} skipped")` over `tracing::error!(%dex, %chain_id, %campaign_id,
"No data source")`. The rendered message should be self-contained and readable
without a structured-log viewer.

## Big-picture architecture

Three runnable services plus a constellation of supporting crates:

- **`metronome/`** — heart of the system. Polls the DB on a cron, indexes new
  campaigns, processes update events from data sources to compute per-account
  reward assignments, and on a separate cron snapshots assignments into a Merkle
  tree (leaves to IPFS/S3, root pushed on-chain).
- **`api/`** — `axum`-based HTTP API serving aggregated data over the same DB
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

### Price resolution pipeline (resolver_server)

`PricesResolver::resolve` (`resolver_server/src/resolvers/prices.rs`) cascades
stages in order; first hit wins, survivors flow to next stage. Each stage is
per-chain optional via a slug field on `ChainConfig` (`resolver_server/src/types.rs`).
Stage is a no-op if its slug is missing for the chain.

1. **Coingecko by ID** (`/simple/price?ids=...`) — base tokens only, keyed by
   per-token CG slug in `chain.base_tokens: Map<Address, String>`. Aggregated
   CEX+DEX, authoritative for canonical assets.
2. **Coingecko curated by contract** (`/simple/token_price/{platform}`) —
   gated on `chain.coingecko_id` (asset-platform slug, e.g. `ethereum`).
3. **Coingecko on-chain / GeckoTerminal** (`/onchain/simple/networks/{network}/token_price/{addrs}`) —
   gated on `chain.geckoterminal_id` (e.g. `eth`). DEX-pool-derived spot.
4. **DefiLlama** — gated on `chain.defillama_id`.
5. **Covalent** (`/v1/pricing/historical_by_addresses_v2/{slug}/USD/{addrs}/`) —
   gated on `chain.covalent_id`.
6. **Dex priceable-pool fallback** — gated on `chain.pricing.enable_dex_fallback`
   (absent → off). Hard error if still unresolved after all stages.

### Fungible asset support gate

HoldFungibleAsset campaign validation + the FE-facing
`GET /fungible-assets/{chain_type}/{chain_id}/{address}` route both 404 unless
`FungibleAssetsDataSource::is_asset_supported(asset)` returns `Ok(true)`.
Covalent backs this via single-page `token_holders_v2?block-height=latest`
probe; `FungibleAssetsResolver` caches probe results
(`chain.caching.fungible_asset_support_cache_ttl`).
