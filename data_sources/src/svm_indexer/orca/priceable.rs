use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeAddress, SerdeF64, SerdeU256},
    },
    utils::humanize_u256,
};
use serde::Deserialize;
use tokio_postgres::types::Type;

use crate::{
    gql::utils::resolve_fee_to_f64,
    svm_indexer::orca::OrcaPriceableSvmIndexerClient,
    traits::amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
};

const ADDRESSES_PER_REQUEST: usize = 100;
const PAGE_SIZE: u32 = 100;

#[derive(Deserialize)]
struct PoolsEnvelope {
    data: Vec<OrcaPool>,
    meta: PoolsMeta,
}

#[derive(Deserialize)]
struct PoolsMeta {
    cursor: PoolsCursor,
}

#[derive(Deserialize)]
struct PoolsCursor {
    next: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrcaPool {
    address: SerdeAddress,
    fee_rate: u32,
    liquidity: SerdeU256,
    price: SerdeF64,
    token_balance_a: SerdeU256,
    token_balance_b: SerdeU256,
    token_a: OrcaToken,
    token_b: OrcaToken,
}

#[derive(Deserialize)]
struct OrcaToken {
    address: SerdeAddress,
    symbol: Option<String>,
    name: Option<String>,
    decimals: i32,
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for OrcaPriceableSvmIndexerClient {
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        self.supports_get_all_pools_with_tvl
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = vec![];
        for chunk in ids.chunks(ADDRESSES_PER_REQUEST) {
            let addresses = chunk
                .iter()
                .map(|id| id.to_base58())
                .collect::<Vec<_>>()
                .join(",");
            let url = format!(
                "{}/v2/solana/pools?addresses={addresses}&size={PAGE_SIZE}",
                self.api_url
            );
            pools.extend(self.fetch_all_pages(&url).await?);
        }

        self.to_priceable_pools(pools)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let user_tokens = addresses
            .iter()
            .map(|address| address.to_base58())
            .collect::<Vec<_>>()
            .join(",");
        let url = format!(
            "{}/v2/solana/pools/search?userTokens={user_tokens}&size={PAGE_SIZE}",
            self.api_url
        );
        let pools = self.fetch_all_pages(&url).await?;

        self.to_priceable_pools(pools)
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut liquidity: HashMap<Address, U256> = HashMap::new();
        if addresses.is_empty() {
            return Ok(liquidity);
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT owner, liquidity
                FROM positions
                WHERE chain_id = $1 AND pool_id = $2 AND owner = ANY($3) AND liquidity > 0",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch active liquidity by owner for pool {pool_id} on chain {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            let owner: Address = row.try_get("owner")?;
            let position_liquidity: U256 = row.try_get("liquidity")?;
            *liquidity.entry(owner).or_default() += position_liquidity;
        }

        Ok(liquidity)
    }
}

impl OrcaPriceableSvmIndexerClient {
    async fn fetch_all_pages(&self, url: &str) -> anyhow::Result<Vec<OrcaPool>> {
        let mut pools = vec![];
        let mut next: Option<String> = None;
        loop {
            let page_url = match &next {
                Some(cursor) => format!("{url}&next={cursor}"),
                None => url.to_string(),
            };
            let envelope: PoolsEnvelope = self
                .http
                .get(&page_url)
                .send()
                .await
                .with_context(|| format!("Could not fetch Orca pools at {page_url}"))?
                .json()
                .await
                .with_context(|| format!("Could not decode Orca pools at {page_url}"))?;
            pools.extend(envelope.data);
            match envelope.meta.cursor.next {
                Some(cursor) => next = Some(cursor),
                None => break,
            }
        }
        Ok(pools)
    }

    fn to_priceable_pools(
        &self,
        pools: Vec<OrcaPool>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        let mut out = HashMap::new();
        for pool in pools {
            let id: AmmPoolId = pool.address.0.into();

            let (Some(symbol_a), Some(name_a), Some(symbol_b), Some(name_b)) = (
                pool.token_a.symbol,
                pool.token_a.name,
                pool.token_b.symbol,
                pool.token_b.name,
            ) else {
                continue;
            };

            // Orca `price` is the amount of token B per unit of token A; token0_price
            // is inverted for token B (token A per unit of token B), and 1 for token A.
            let price = pool.price.0;

            out.insert(
                id,
                PriceableAmmPool {
                    id,
                    dex: self.dex.clone(),
                    amm: Amm::Orca,
                    liquidity_type: AmmPoolLiquidityType::Concentrated,
                    liquidity: pool.liquidity.0,
                    fee: resolve_fee_to_f64(pool.fee_rate as i32, self.fee_unit),
                    tokens: vec![
                        PriceableToken {
                            address: pool.token_a.address.0,
                            decimals: pool.token_a.decimals,
                            symbol: symbol_a,
                            name: name_a,
                            tvl: humanize_u256(pool.token_balance_a.0, pool.token_a.decimals as u8)
                                .with_context(|| {
                                    format!(
                                        "Could not humanize token 0 amount {} with decimals {}",
                                        pool.token_balance_a.0, pool.token_a.decimals
                                    )
                                })?,
                            token0_price: 1.0,
                        },
                        PriceableToken {
                            address: pool.token_b.address.0,
                            decimals: pool.token_b.decimals,
                            symbol: symbol_b,
                            name: name_b,
                            tvl: humanize_u256(pool.token_balance_b.0, pool.token_b.decimals as u8)
                                .with_context(|| {
                                    format!(
                                        "Could not humanize token 1 amount {} with decimals {}",
                                        pool.token_balance_b.0, pool.token_b.decimals
                                    )
                                })?,
                            token0_price: if price == 0.0 { 0.0 } else { 1.0 / price },
                        },
                    ],
                },
            );
        }
        Ok(out)
    }
}
