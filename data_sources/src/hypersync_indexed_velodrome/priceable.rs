use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    types::{
        address::Address, amm::Amm, amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
    },
    utils::humanize_u256,
};
use tokio_postgres::types::Type;

use crate::{
    gql::utils::resolve_fee_to_f64,
    traits::{
        DataSource,
        amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
    },
};

const CHAIN_ADAPTER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

pub struct HypersyncIndexedVelodromePriceableClient {
    chain_id: i32,
    pool: Pool,
    chain_adapter: ChainAdapterClient,
    cl_factory_addresses: HashSet<Address>,
    dex: String,
    fee_unit: Option<u32>,
}

impl HypersyncIndexedVelodromePriceableClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        chain_adapter_url: String,
        cl_factory_addresses: HashSet<Address>,
        dex: String,
        fee_unit: Option<u32>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            chain_adapter: ChainAdapterClient::new(
                chain_id,
                chain_adapter_url,
                CHAIN_ADAPTER_TIMEOUT,
            )?,
            cl_factory_addresses,
            dex,
            fee_unit,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for HypersyncIndexedVelodromePriceableClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for HypersyncIndexedVelodromePriceableClient {
    /// Enumerating the DEX would mean indexing every pool, which is exactly what
    /// the JIT indexer exists to avoid. Pools are resolved one address at a
    /// time instead.
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        false
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let pools = self
            .chain_adapter
            .fetch_concentrated_amm_pools(Amm::Velodrome, ids.into_iter().collect())
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pools from the chain adapter on chain {}",
                    self.chain_id
                )
            })?;

        let mut resolved = HashMap::with_capacity(pools.len());
        for (id, pool) in pools {
            // Velodrome runs more than one CL factory per chain, one per pool
            // implementation generation; anything from another DEX is not ours
            // to price.
            if !self.cl_factory_addresses.contains(&pool.factory) {
                continue;
            }

            let token_1_price_in_token_0 = token_1_price_in_token_0(
                pool.sqrt_price_x96,
                pool.token_0.decimals,
                pool.token_1.decimals,
            );

            resolved.insert(
                id,
                PriceableAmmPool {
                    id,
                    dex: self.dex.clone(),
                    amm: Amm::Velodrome,
                    liquidity_type: AmmPoolLiquidityType::Concentrated,
                    liquidity: pool.liquidity,
                    tokens: vec![
                        PriceableToken {
                            address: pool.token_0.address,
                            decimals: pool.token_0.decimals,
                            symbol: pool.token_0.symbol,
                            name: pool.token_0.name,
                            tvl: humanize_u256(pool.token_0.balance, pool.token_0.decimals as u8)?,
                            token0_price: 1.0,
                        },
                        PriceableToken {
                            address: pool.token_1.address,
                            decimals: pool.token_1.decimals,
                            symbol: pool.token_1.symbol,
                            name: pool.token_1.name,
                            tvl: humanize_u256(pool.token_1.balance, pool.token_1.decimals as u8)?,
                            token0_price: token_1_price_in_token_0,
                        },
                    ],
                    fee: resolve_fee_to_f64(pool.fee as i32, self.fee_unit),
                },
            );
        }

        Ok(resolved)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        _: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        anyhow::bail!(
            "Indexed Velodrome data source cannot enumerate pools by token; pools are resolved by id"
        )
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                // The head tables this reads stop moving as soon as the pool is
                // paused, so without the active check a pool whose campaign is
                // over would keep serving its final liquidity as if it were
                // current.
                "SELECT p.owner, SUM(p.liquidity) AS liquidity
                FROM positions p
                    JOIN pools pl ON pl.chain_id = p.chain_id AND pl.address = p.pool_address
                    JOIN indexing_checkpoints ic ON ic.chain_id = p.chain_id
                        AND ic.pool_address = p.pool_address AND ic.active
                WHERE p.chain_id = $1 AND p.pool_address = $2 AND p.owner = ANY($3)
                    AND p.liquidity > 0
                    AND p.lower_tick <= pl.tick AND p.upper_tick > pl.tick
                GROUP BY p.owner",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch active liquidity for pool {pool_id} on chain {}",
                    self.chain_id
                )
            })?;

        let mut resolved = HashMap::with_capacity(rows.len());
        for row in rows {
            resolved.insert(row.try_get("owner")?, row.try_get("liquidity")?);
        }
        Ok(resolved)
    }
}

fn token_1_price_in_token_0(
    sqrt_price_x96: U256,
    token_0_decimals: i32,
    token_1_decimals: i32,
) -> f64 {
    let sqrt_price = f64::from(sqrt_price_x96) / 2f64.powi(96);
    let token_1_per_token_0 =
        sqrt_price * sqrt_price * 10f64.powi(token_0_decimals) / 10f64.powi(token_1_decimals);
    if token_1_per_token_0 == 0.0 {
        return 0.0;
    }
    1.0 / token_1_per_token_0
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_token_1_price_in_token_0() {
        // Live Ink kBTC (8 decimals) / SolvBTC (18 decimals) pool at tick
        // 230279: both track BTC, so a unit of either is worth about a unit of
        // the other once the ten decimal places between them are accounted for.
        let sqrt_price_x96 =
            U256::from_str_radix("7926743636102111341716780086371692", 10).unwrap();
        let price = token_1_price_in_token_0(sqrt_price_x96, 8, 18);
        assert!(
            (price - 0.999_009_325_411_579_8).abs() < 1e-12,
            "expected roughly 0.9990093254115798, got {price}"
        );
    }

    #[test]
    fn test_token_1_price_in_token_0_uninitialized_pool() {
        assert_eq!(token_1_price_in_token_0(U256::ZERO, 18, 18), 0.0);
    }
}
