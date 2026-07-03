use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use alloy::primitives::U256;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
    utils::humanize_u256,
};
use metrom_resolver_commons::{
    LpTokenDetails, PricedToken, PricedTokenWithTotalSupply, ProtocolTokenDetails, Token,
    TokenDetails,
};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::{
    db::{Db, amm_pool_lp_tokens::AmmPoolLpTokenInsert},
    resolvers::prices::PricesResolver,
};

pub struct TokensResolver {
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    total_supply_cache: Cache<Address, U256>,
    tokens_cache: Cache<Address, Token>,
    non_lp_negative_cache: Cache<Address, ()>,
    token_protocols_cache: Cache<Address, Option<String>>,
    dex_aliases: HashMap<String, String>,
}

impl TokensResolver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        total_supply_cache_ttl: Duration,
        tokens_cache_ttl: Duration,
        non_lp_negative_cache_ttl: Duration,
        token_protocols_cache_ttl: Duration,
        dex_aliases: HashMap<String, String>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            db,
            total_supply_cache: Cache::builder()
                .time_to_live(total_supply_cache_ttl)
                .build(),
            tokens_cache: Cache::builder().time_to_live(tokens_cache_ttl).build(),
            non_lp_negative_cache: Cache::builder()
                .time_to_live(non_lp_negative_cache_ttl)
                .build(),
            token_protocols_cache: Cache::builder()
                .time_to_live(token_protocols_cache_ttl)
                .build(),
            dex_aliases,
        }
    }

    pub async fn resolve_unpriced(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
    ) -> Result<HashMap<Address, Token>, ApiError> {
        let mut resolved = HashMap::new();

        let mut unresolved_addresses = HashSet::new();
        for address in addresses {
            if let Some(cached) = self.tokens_cache.get(&address).await {
                resolved.insert(address, cached);
            } else {
                unresolved_addresses.insert(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let tokens = chain_adapter_client
            .fetch_tokens_metadata(unresolved_addresses)
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch tokens metadadta from chain adapter client for chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause.into()),
            })?;

        for (address, token) in tokens {
            resolved.insert(address, token.clone());
            self.tokens_cache.insert(address, token).await;
        }

        Ok(resolved)
    }

    pub async fn resolve_total_supplies(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
    ) -> Result<HashMap<Address, U256>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_addresses = HashSet::new();
        for address in addresses {
            if let Some(cached) = self.total_supply_cache.get(&address).await {
                resolved.insert(address, cached);
            } else {
                unresolved_addresses.insert(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let fetched = chain_adapter_client
            .fetch_circulating_supplies(unresolved_addresses)
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch circulating supplies from chain adapter for chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause.into()),
            })?;

        for (address, total_supply) in fetched {
            self.total_supply_cache.insert(address, total_supply).await;
            resolved.insert(address, total_supply);
        }

        Ok(resolved)
    }

    pub async fn resolve_priced(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedToken>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut resolved_unpriced = self
            .resolve_unpriced(addresses.clone(), chain_adapter_client)
            .await?;

        let resolved_prices = prices_resolver
            .resolve(addresses.clone(), self, chain_adapter_client)
            .await?;

        let (mut lp_details, mut protocol_details) = futures::join!(
            self.resolve_lp_token_details(addresses.clone(), prices_resolver),
            self.resolve_protocol_details(addresses),
        );

        for (address, usd_price) in resolved_prices {
            let token_metadata = resolved_unpriced.remove(&address).ok_or_else(|| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not find metadata for token with address {} in chain with type {} and id {}",
                    address, self.chain_type, self.chain_id,
                ),
                cause: None,
            })?;

            resolved.insert(
                address,
                PricedToken {
                    decimals: token_metadata.decimals,
                    symbol: token_metadata.symbol,
                    name: token_metadata.name,
                    usd_price,
                    details: merge_details(
                        lp_details.remove(&address),
                        protocol_details.remove(&address),
                    ),
                },
            );
        }

        Ok(resolved)
    }

    pub async fn resolve_priced_with_usd_total_supply(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedTokenWithTotalSupply>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let chain_type = self.chain_type;
        let chain_id = self.chain_id;
        let count = addresses.len();

        tracing::info!(%chain_type, chain_id, count, "resolve_priced_with_usd_total_supply: start");

        let step = Instant::now();
        let mut resolved_unpriced = self
            .resolve_unpriced(addresses.clone(), chain_adapter_client)
            .await?;
        tracing::info!(
            %chain_type, chain_id, count,
            elapsed_ms = step.elapsed().as_millis() as u64,
            "resolve_priced_with_usd_total_supply: resolve_unpriced done"
        );

        let step = Instant::now();
        let total_supplies_fut = async {
            let s = Instant::now();
            tracing::info!(%chain_type, chain_id, count, "resolve_priced_with_usd_total_supply: resolve_total_supplies start");
            let r = self.resolve_total_supplies(addresses.clone(), chain_adapter_client).await;
            tracing::info!(
                %chain_type, chain_id, count, ok = r.is_ok(),
                elapsed_ms = s.elapsed().as_millis() as u64,
                "resolve_priced_with_usd_total_supply: resolve_total_supplies done"
            );
            r
        };
        let prices_fut = async {
            let s = Instant::now();
            tracing::info!(%chain_type, chain_id, count, "resolve_priced_with_usd_total_supply: prices_resolver.resolve start");
            let r = prices_resolver.resolve(addresses.clone(), self, chain_adapter_client).await;
            tracing::info!(
                %chain_type, chain_id, count, ok = r.is_ok(),
                elapsed_ms = s.elapsed().as_millis() as u64,
                "resolve_priced_with_usd_total_supply: prices_resolver.resolve done"
            );
            r
        };
        let (total_supplies, resolved_prices) = futures::try_join!(total_supplies_fut, prices_fut)?;
        tracing::info!(
            %chain_type, chain_id, count,
            elapsed_ms = step.elapsed().as_millis() as u64,
            "resolve_priced_with_usd_total_supply: try_join done"
        );

        let step = Instant::now();
        let lp_details_fut = async {
            let s = Instant::now();
            tracing::info!(%chain_type, chain_id, count, "resolve_priced_with_usd_total_supply: resolve_lp_token_details start");
            let r = self.resolve_lp_token_details(addresses.clone(), prices_resolver).await;
            tracing::info!(
                %chain_type, chain_id, count,
                elapsed_ms = s.elapsed().as_millis() as u64,
                "resolve_priced_with_usd_total_supply: resolve_lp_token_details done"
            );
            r
        };
        let protocol_details_fut = async {
            let s = Instant::now();
            tracing::info!(%chain_type, chain_id, count, "resolve_priced_with_usd_total_supply: resolve_protocol_details start");
            let r = self.resolve_protocol_details(addresses.clone()).await;
            tracing::info!(
                %chain_type, chain_id, count,
                elapsed_ms = s.elapsed().as_millis() as u64,
                "resolve_priced_with_usd_total_supply: resolve_protocol_details done"
            );
            r
        };
        let (mut lp_details, mut protocol_details) = futures::join!(lp_details_fut, protocol_details_fut);
        tracing::info!(
            %chain_type, chain_id, count,
            elapsed_ms = step.elapsed().as_millis() as u64,
            "resolve_priced_with_usd_total_supply: details join done"
        );

        for address in addresses {
            let total_supply = match total_supplies.get(&address).copied() {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "No circulating supply returned for token with address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };
            let usd_price = match resolved_prices.get(&address).copied() {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "No resolved price for address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };
            let token_metadata = match resolved_unpriced.remove(&address) {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "Could not find metadata for token with address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };

            resolved.insert(
                address,
                self.build_priced(
                    address,
                    token_metadata.decimals,
                    token_metadata.symbol,
                    token_metadata.name,
                    usd_price,
                    total_supply,
                    merge_details(
                        lp_details.remove(&address),
                        protocol_details.remove(&address),
                    ),
                )?,
            );
        }

        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_priced(
        &self,
        address: Address,
        decimals: i32,
        symbol: String,
        name: String,
        usd_price: f64,
        total_supply: U256,
        details: Option<TokenDetails>,
    ) -> Result<PricedTokenWithTotalSupply, ApiError> {
        let humanized = humanize_u256(total_supply, decimals as u8).map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not humanize total supply for token with address {address} on chain with type {} and id {}",
                self.chain_type, self.chain_id,
            ),
            cause: Some(cause),
        })?;
        let usd_total_supply = humanized * usd_price;
        Ok(PricedTokenWithTotalSupply {
            decimals,
            symbol,
            name,
            usd_price,
            total_supply,
            usd_total_supply,
            details,
        })
    }

    pub async fn resolve_lp_token_details(
        &self,
        addresses: HashSet<Address>,
        prices_resolver: &PricesResolver,
    ) -> HashMap<Address, LpTokenDetails> {
        if addresses.is_empty() {
            return HashMap::new();
        }
        let db = self.db.as_ref();

        let mut probe_candidates = HashSet::new();
        for address in &addresses {
            if self.non_lp_negative_cache.get(address).await.is_none() {
                probe_candidates.insert(*address);
            }
        }

        let mut out = match db
            .read_amm_pool_lp_token_details(self.chain_type, self.chain_id, &probe_candidates)
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not read amm pool lp token details, skipping details enrichment: {err:?}",
                );
                return HashMap::new();
            }
        };

        let still_unknown: HashSet<Address> = probe_candidates
            .iter()
            .filter(|address| !out.contains_key(address))
            .copied()
            .collect();

        if still_unknown.is_empty() {
            return out;
        }

        let pools = prices_resolver.resolve_pools(still_unknown.clone()).await;

        for address in &still_unknown {
            if !pools.contains_key(address) {
                self.non_lp_negative_cache.insert(*address, ()).await;
            }
        }

        if pools.is_empty() {
            return out;
        }

        let mut inserts = Vec::with_capacity(pools.len());
        for (address, pool) in pools {
            let (
                Some(base_address),
                Some(base_symbol),
                Some(quote_address),
                Some(quote_symbol),
            ) = (
                pool.base_token_address,
                pool.base_token_symbol,
                pool.quote_token_address,
                pool.quote_token_symbol,
            ) else {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    %address,
                    "Pool returned without base/quote token address or symbol, skipping LP classification",
                );
                continue;
            };

            let Some(dex) = self.dex_aliases.get(&pool.dex_id).cloned() else {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    %address,
                    raw_dex_id = %pool.dex_id,
                    "Upstream dex id not aliased in chain config, skipping LP classification",
                );
                continue;
            };

            inserts.push(AmmPoolLpTokenInsert {
                address,
                dex: dex.clone(),
                base_token_address: base_address,
                base_token_symbol: base_symbol.clone(),
                quote_token_address: quote_address,
                quote_token_symbol: quote_symbol.clone(),
            });
            out.insert(
                address,
                LpTokenDetails {
                    dex,
                    base_token_address: base_address,
                    base_token_symbol: base_symbol,
                    quote_token_address: quote_address,
                    quote_token_symbol: quote_symbol,
                },
            );
        }

        if let Err(err) = db
            .write_amm_pool_lp_tokens(self.chain_type, self.chain_id, inserts)
            .await
        {
            tracing::warn!(
                chain_type = %self.chain_type,
                chain_id = self.chain_id,
                "Could not persist newly classified LP tokens, details will be re-derived on next request: {err:?}",
            );
        }

        out
    }

    pub async fn resolve_token_details(
        &self,
        addresses: HashSet<Address>,
        prices_resolver: &PricesResolver,
    ) -> HashMap<Address, TokenDetails> {
        if addresses.is_empty() {
            return HashMap::new();
        }

        let (mut lp_details, mut protocol_details) = futures::join!(
            self.resolve_lp_token_details(addresses.clone(), prices_resolver),
            self.resolve_protocol_details(addresses.clone()),
        );

        let mut out = HashMap::with_capacity(addresses.len());
        for address in addresses {
            if let Some(details) =
                merge_details(lp_details.remove(&address), protocol_details.remove(&address))
            {
                out.insert(address, details);
            }
        }
        out
    }

    pub async fn resolve_protocol_details(
        &self,
        addresses: HashSet<Address>,
    ) -> HashMap<Address, String> {
        if addresses.is_empty() {
            return HashMap::new();
        }

        let mut out = HashMap::new();
        let mut to_probe = HashSet::new();
        for address in addresses {
            match self.token_protocols_cache.get(&address).await {
                Some(Some(slug)) => {
                    out.insert(address, slug);
                }
                Some(None) => {}
                None => {
                    to_probe.insert(address);
                }
            }
        }

        if to_probe.is_empty() {
            return out;
        }

        let rows = match self
            .db
            .read_token_protocols(self.chain_type, self.chain_id, &to_probe)
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not read token protocols, skipping protocol details enrichment: {err:?}",
                );
                return out;
            }
        };

        for address in to_probe {
            let cached_value = rows.get(&address).cloned();
            self.token_protocols_cache
                .insert(address, cached_value.clone())
                .await;
            if let Some(slug) = cached_value {
                out.insert(address, slug);
            }
        }

        out
    }
}

fn merge_details(
    lp: Option<LpTokenDetails>,
    protocol_slug: Option<String>,
) -> Option<TokenDetails> {
    if let Some(lp) = lp {
        Some(TokenDetails::Lp(Box::new(lp)))
    } else {
        protocol_slug.map(|slug| TokenDetails::Protocol(ProtocolTokenDetails { slug }))
    }
}
