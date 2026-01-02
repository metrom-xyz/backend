use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    types::{
        address::Address, amm::Amm, amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
    },
    utils::sqrt_price_to_price,
};
use tokio_postgres::{Row, types::Type};

use crate::{
    aptos_indexer::hyperion::HyperionPriceableAptosIndexerClient,
    humanize_u256,
    traits::amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
};

#[async_trait::async_trait]
impl PriceableAmmDataSource for HyperionPriceableAptosIndexerClient {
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

        let mut pools = HashMap::new();

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH latest_pool_versions AS (
                    SELECT DISTINCT ON (pv.pool_id)
                        pv.chain_id,
                        pv.pool_id,
                        pv.token_a_tvl,
                        pv.token_b_tvl,
                        pv.liquidity,
                        pv.sqrt_price_x64
                    FROM pool_versions pv
                    WHERE pv.chain_id = $1
                    AND pv.pool_id = ANY($2)
                    ORDER BY pv.pool_id, pv.block_number DESC
                )
                SELECT DISTINCT ON (lpv.pool_id)
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t0.name AS t0_name,
                    t0.symbol AS t0_symbol,
                    lpv.token_a_tvl AS t0_tvl,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    t1.name AS t1_name,
                    t1.symbol AS t1_symbol,
                    lpv.token_b_tvl AS t1_tvl,
                    p.fee,
                    p.id,
                    lpv.liquidity,
                    lpv.sqrt_price_x64
                FROM latest_pool_versions lpv
                    JOIN pools p ON p.chain_id = lpv.chain_id
                        AND p.id = lpv.pool_id
                    JOIN tokens t0 ON t0.chain_id = p.chain_id
                        AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id
                        AND t1.address = p.token_b",
                &[(&self.chain_id, Type::INT4), (&ids, Type::BYTEA_ARRAY)],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch priceable pools by ids in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            if let Some(pool) = convert_priceable_amm_pool(row, self.dex.clone(), self.fee_unit)? {
                pools.insert(pool.id, pool);
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if base_token_addresses.is_empty() || quote_token_addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH latest_pool_versions AS (
                    SELECT DISTINCT ON (pv.pool_id)
                        pv.chain_id,
                        pv.pool_id,
                        pv.token_a_tvl,
                        pv.token_b_tvl,
                        pv.liquidity,
                        pv.sqrt_price_x64
                    FROM pool_versions pv
                    WHERE pv.chain_id = $1
                    AND pv.pool_id = ANY($2)
                    ORDER BY pv.pool_id, pv.block_number DESC
                )
                SELECT
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t0.name AS t0_name,
                    t0.symbol AS t0_symbol,
                    pv.token_a_tvl AS t0_tvl,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    t1.name AS t1_name,
                    t1.symbol AS t1_symbol,
                    pv.token_b_tvl AS t1_tvl,
                    p.fee,
                    p.id,
                    pv.liquidity
                FROM pools p
                    JOIN latest_pool_versions lpv ON p.chain_id = lpv.chain_id
                        AND p.id = lpv.pool_id
                    JOIN tokens t0 ON t0.chain_id = p.chain_id
                        AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id
                        AND t1.address = p.token_b
                WHERE pv.chain_id = $1
                    AND (
                        (p.token_a = ANY($2) AND p.token_b = ANY($3))
                        OR (p.token_a = ANY($3) AND p.token_b = ANY($2))
                    )
                ORDER BY pv.pool_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&base_token_addresses, Type::BYTEA_ARRAY),
                    (&quote_token_addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch priceable pools by tokens in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            if let Some(pool) = convert_priceable_amm_pool(row, self.dex.clone(), self.fee_unit)? {
                pools.insert(pool.id, pool);
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH latest_pool_versions AS (
                    SELECT DISTINCT ON (pv.pool_id)
                        pv.chain_id,
                        pv.pool_id,
                        pv.token_a_tvl,
                        pv.token_b_tvl,
                        pv.liquidity,
                        pv.sqrt_price_x64
                    FROM pool_versions pv
                    WHERE pv.chain_id = $1
                    AND pv.pool_id = ANY($2)
                    ORDER BY pv.pool_id, pv.block_number DESC
                )
                SELECT
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t0.name AS t0_name,
                    t0.symbol AS t0_symbol,
                    lpv.token_a_tvl AS t0_tvl,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    t1.name AS t1_name,
                    t1.symbol AS t1_symbol,
                    lpv.token_b_tvl AS t1_tvl,
                    p.fee,
                    p.id,
                    lpv.liquidity,
                    lpv.sqrt_price_x64
                FROM pools p
                    JOIN latest_pool_versions lpv ON p.chain_id = lpv.chain_id
                        AND p.id = lpv.pool_id 
                    JOIN tokens t0 ON t0.chain_id = p.chain_id
                        AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id
                        AND t1.address = p.token_b
                WHERE pv.chain_id = $1
                    AND (p.token_a = ANY($2) OR p.token_b = ANY($2))
                ORDER BY pv.pool_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch priceable pools containing tokens in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            if let Some(pool) = convert_priceable_amm_pool(row, self.dex.clone(), self.fee_unit)? {
                pools.insert(pool.id, pool);
            }
        }

        Ok(pools)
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
                "SELECT DISTINCT ON (pv.position_id)
                    pv.owner,
                    pv.liquidity
                FROM position_versions pv
                WHERE pv.chain_id = $1
                    AND pv.pool_id = $2
                    AND pv.owner = ANY($3)
                    AND pv.liquidity > 0
                ORDER BY pv.position_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch active liquidity for addresses in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            let by_owner = liquidity.entry(row.try_get("owner")?).or_default();
            let liquidity: U256 = row.try_get("liquidity")?;
            *by_owner += liquidity;
        }

        Ok(liquidity)
    }
}

fn convert_priceable_amm_pool(
    row: Row,
    dex: String,
    fee_unit: Option<u32>,
) -> anyhow::Result<Option<PriceableAmmPool<PriceableToken>>> {
    let fee = if let Some(fee_unit) = fee_unit {
        let fee: i32 = row.try_get("fee")?;
        Some(fee as f64 / fee_unit as f64)
    } else {
        None
    };

    let t0_decimals: i32 = row.try_get("t0_decimals")?;
    let t1_decimals: i32 = row.try_get("t1_decimals")?;
    let sqrt_price_x64: U256 = row.try_get("sqrt_price_x64")?;
    let token1_price = sqrt_price_to_price(sqrt_price_x64, 64, t0_decimals, t1_decimals)
        .with_context(|| {
            format!("Could not convert sqrt price x64 {sqrt_price_x64} to humanized price")
        })?;

    Ok(Some(PriceableAmmPool {
        dex,
        amm: Amm::Hyperion,
        liquidity_type: AmmPoolLiquidityType::Concentrated,
        liquidity: row.try_get("liquidity")?,
        id: row.try_get("id")?,
        tokens: vec![
            PriceableToken {
                address: row.try_get("t0_address")?,
                decimals: t0_decimals,
                name: row.try_get("t0_name")?,
                symbol: row.try_get("t0_symbol")?,
                tvl: humanize_u256(row.try_get("t0_tvl")?, t0_decimals as u8)?,
                token0_price: 1.0,
            },
            PriceableToken {
                address: row.try_get("t1_address")?,
                decimals: t1_decimals,
                name: row.try_get("t1_name")?,
                symbol: row.try_get("t1_symbol")?,
                tvl: humanize_u256(row.try_get("t1_tvl")?, t1_decimals as u8)?,
                token0_price: 1.0 / token1_price,
            },
        ],
        fee,
    }))
}
