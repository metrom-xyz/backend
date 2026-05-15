# CG Token Prices Resolver — Implementation Plan

> Scratch file. Do not commit.

## Goal

Add Coingecko per-contract token price step to `PricesResolver`, between the
current base-token resolve and DefiLlama. Gate the existing dex-based pool
fallback behind a config flag.

## Locked decisions

- Base tokens stay resolved via CG `/simple/price?ids=...` (native sentinels
  present in base-token lists prevent moving to contract-based for all tokens).
- New per-contract path uses CG `/simple/token_price/{platform_id}?contract_addresses=...`.
- Single `CoingeckoResolver` struct holds both caches + both methods.
  - `base_token_cache: Cache<String, f64>` (existing)
  - `contract_cache: Cache<(ChainType, i32, Address), f64>` (new)
- CG-contract resolver returns partial results; empty if chain lacks platform_id.
  Never errors on miss (DefiLlama is the next stage).
- DefiLlama chain id and CG platform id are NOT shareable — slugs differ
  (`polygon` vs `polygon-pos`, `bsc` vs `binance-smart-chain`, etc.).
- Hard error on full miss preserved (current behavior).
- Dex fallback gated by `pricing.enable_dex_fallback: Option<bool>`, default on.

## Phases

### Phase 1 — plumbing (no behavior change)

- `commons/src/clients/coingecko.rs`
  - Add `fetch_token_prices_by_contract(platform_id: &str, addresses: HashSet<Address>) -> HashMap<Address, f64>`.
  - URL: `{base}/simple/token_price/{platform_id}?contract_addresses=<csv>&vs_currencies=usd`.
  - Same `x-cg-pro-api-key` header, same rate limiter.
- `resolver_server/src/resolvers/coingecko.rs`
  - Add `contract_cache: Cache<(ChainType, i32, Address), f64>`.
  - Add `platform_ids: ByChainTypeAndId<String>` field.
  - Add `resolve_token_prices_by_contract(chain_type, chain_id, addresses)` method (partial; empty for chains without platform id).
  - Update `CoingeckoResolver::new` signature to accept `platform_ids`.
- `resolver_server/src/lib.rs`
  - Pass empty `HashMap::new()` to `CoingeckoResolver::new` for now.
- Status: compiles. No pipeline change. New method unused.

### Phase 2 — config wiring

- Per-chain `coingecko_platform_id: Option<String>` config field.
- Build `coingecko_platform_ids: ByChainTypeAndId<String>` in `lib.rs`
  alongside `defillama_chain_ids`.
- Pass into `CoingeckoResolver::new`.
- Update `resolver_server/.config.example.yaml`.

### Phase 3 — pipeline integration

- `PricesResolver::resolve`:
  - After base-token resolve + strip, call
    `coingecko_resolver.resolve_token_prices_by_contract(chain_type, chain_id, unresolved)`.
  - Strip CG-contract hits before DefiLlama call.
- No new param on `PricesResolver::resolve` (existing `coingecko_resolver` covers both).

### Phase 4 — dex fallback flag

- Per-chain `pricing.enable_dex_fallback: Option<bool>` (absent → `true`).
- Pass into `PricesResolver::new`. Gate dex block behind flag.

### Phase 5 — tests

- Unit test: `CoingeckoResolver::resolve_token_prices_by_contract` w/ wiremock for `/simple/token_price/{platform_id}`.
- Integration tests for `PricesResolver::resolve`:
  - CG-contract hits → DefiLlama not called.
  - CG-contract miss → DefiLlama hits.
  - Both miss + dex on → dex resolves.
  - Both miss + dex off → `ApiError`.

## Open follow-ups

- Audit per-chain CG platform coverage before phase 2 rollout (some chains may
  lack a usable platform id; those simply skip the CG-contract step).
- Tokens currently rescued only by dex fallback will start hard-erroring once
  flag flipped off. Decision tracked in phase 4 rollout (don't flip off
  globally until audit).
