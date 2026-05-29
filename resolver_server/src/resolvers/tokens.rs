use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::U256;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
    utils::humanize_u256,
};
use metrom_resolver_commons::{
    LpTokenExtension, PricedToken, PricedTokenWithTotalSupply, Token, TokenExtension,
};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::{
    db::{Db, amm_pool_lp_tokens::AmmPoolLpTokenInsert},
    resolvers::{
        coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
        prices::PricesResolver,
    },
};

pub struct TokensResolver {
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    total_supply_cache: Cache<Address, U256>,
    tokens_cache: Cache<Address, Token>,
    non_lp_negative_cache: Cache<Address, ()>,
}

impl TokensResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        total_supply_cache_ttl: Duration,
        tokens_cache_ttl: Duration,
        non_lp_negative_cache_ttl: Duration,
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
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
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
            .resolve(
                addresses.clone(),
                coingecko_resolver,
                defillama_resolver,
                covalent_resolver,
                self,
                chain_adapter_client,
            )
            .await?;

        let mut extensions = self
            .resolve_lp_token_extensions(addresses, coingecko_resolver)
            .await;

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
                    extension: extensions.remove(&address).map(TokenExtension::Lp),
                },
            );
        }

        Ok(resolved)
    }

    pub async fn resolve_priced_with_usd_total_supply(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedTokenWithTotalSupply>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut resolved_unpriced = self
            .resolve_unpriced(addresses.clone(), chain_adapter_client)
            .await?;

        let (total_supplies, resolved_prices) = futures::try_join!(
            self.resolve_total_supplies(addresses.clone(), chain_adapter_client),
            prices_resolver.resolve(
                addresses.clone(),
                coingecko_resolver,
                defillama_resolver,
                covalent_resolver,
                self,
                chain_adapter_client,
            ),
        )?;

        let mut extensions = self
            .resolve_lp_token_extensions(addresses.clone(), coingecko_resolver)
            .await;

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
                    extensions.remove(&address).map(TokenExtension::Lp),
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
        extension: Option<TokenExtension>,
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
            extension,
        })
    }

    pub async fn resolve_lp_token_extensions(
        &self,
        addresses: HashSet<Address>,
        coingecko_resolver: &CoingeckoResolver,
    ) -> HashMap<Address, LpTokenExtension> {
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
            .read_amm_pool_lp_token_extensions(self.chain_type, self.chain_id, &probe_candidates)
            .await
        {
            Ok(rows) => rows,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not read amm pool lp token extensions, skipping extension enrichment: {err:?}",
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

        let pools = match coingecko_resolver
            .resolve_pools_onchain(self.chain_type, self.chain_id, still_unknown.clone())
            .await
        {
            Ok(pools) => pools,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not probe Geckoterminal for unknown LP token candidates, skipping extension enrichment for them: {err:?}",
                );
                return out;
            }
        };

        for address in &still_unknown {
            if !pools.contains_key(address) {
                self.non_lp_negative_cache.insert(*address, ()).await;
            }
        }

        if pools.is_empty() {
            return out;
        }

        let mut dex_names = match db.read_dex_names(self.chain_type, self.chain_id).await {
            Ok(map) => map,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not read dex names, falling back to dex_id as display name: {err:?}",
                );
                HashMap::new()
            }
        };

        let any_unknown_dex = pools
            .values()
            .any(|pool| !dex_names.contains_key(&pool.dex_id));
        if any_unknown_dex {
            match coingecko_resolver
                .fetch_dexes_onchain(self.chain_type, self.chain_id)
                .await
            {
                Ok(dexes) if !dexes.is_empty() => {
                    if let Err(err) = db
                        .write_dexes(self.chain_type, self.chain_id, dexes.clone())
                        .await
                    {
                        tracing::warn!(
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "Could not persist refreshed dexes table: {err:?}",
                        );
                    }
                    for dex in dexes {
                        dex_names.insert(dex.id, dex.name);
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        "Could not refresh dexes table on unknown dex_id, falling back to dex_id as display name: {err:?}",
                    );
                }
            }
        }

        let mut inserts = Vec::with_capacity(pools.len());
        for (address, pool) in pools {
            let (Some(base_symbol), Some(quote_symbol)) =
                (pool.base_token_symbol, pool.quote_token_symbol)
            else {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    %address,
                    "Geckoterminal pool returned without base/quote token symbols, skipping LP classification",
                );
                continue;
            };
            let dex_name = dex_names
                .get(&pool.dex_id)
                .cloned()
                .unwrap_or_else(|| pool.dex_id.clone());

            inserts.push(AmmPoolLpTokenInsert {
                address,
                dex_id: pool.dex_id.clone(),
                base_token_symbol: base_symbol.clone(),
                quote_token_symbol: quote_symbol.clone(),
            });
            out.insert(
                address,
                LpTokenExtension {
                    dex_id: pool.dex_id,
                    dex_name,
                    base_token_symbol: base_symbol,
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
                "Could not persist newly classified LP tokens, extensions will be re-derived on next request: {err:?}",
            );
        }

        out
    }
}
