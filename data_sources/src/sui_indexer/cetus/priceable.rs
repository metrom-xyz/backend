mod gql;

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use alloy::{
    hex::ToHexExt,
    primitives::{I256, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use deadpool_postgres::Pool;
use metrom_chain_adapter_client::{ChainAdapterClient, Token};
use metrom_commons::{
    types::{
        address::Address, amm::Amm, amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
    },
    utils::{humanize_u256, sqrt_price_to_price},
};
use tokio_postgres::types::Type;

use crate::{
    clients::gql::GqlClient,
    traits::{
        DataSource,
        amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
    },
};

// Cetus pool sqrt prices are Q64.64.
const SQRT_PRICE_FRACTION_BITS: i64 = 64;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

struct ResolvedPool {
    id: AmmPoolId,
    token_a: Address,
    token_b: Address,
    reserve_a: U256,
    reserve_b: U256,
    liquidity: U256,
    sqrt_price: U256,
    fee_rate: U256,
}

pub struct CetusPriceableSuiClient {
    chain_id: i32,
    gql: GqlClient,
    pool: Pool,
    chain_adapter: ChainAdapterClient,
    pool_type: String,
    dex: String,
    fee_unit: Option<u32>,
    supports_get_all_pools_with_tvl: bool,
}

impl CetusPriceableSuiClient {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        graphql_url: String,
        chain_adapter_url: String,
        cetus_package_id: Address,
        dex: String,
        fee_unit: Option<u32>,
        supports_get_all_pools_with_tvl: bool,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            gql: GqlClient::new(graphql_url).context("Could not build Sui GraphQL client")?,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            chain_adapter: ChainAdapterClient::new(chain_id, chain_adapter_url, CHAIN_ADAPTER_TIMEOUT)
                .context("Could not build chain adapter client")?,
            pool_type: format!("{}::pool::Pool", cetus_package_id.encode_hex_with_prefix()),
            dex,
            fee_unit,
            supports_get_all_pools_with_tvl,
        })
    }

    async fn build_pools_with_metadata(
        &self,
        resolved: Vec<ResolvedPool>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        let mut addresses: HashSet<Address> = HashSet::new();
        for pool in &resolved {
            addresses.insert(pool.token_a);
            addresses.insert(pool.token_b);
        }

        // The chain adapter resolves coin metadata behind a heavy cache, keyed by
        // token address.
        let metadata = self
            .chain_adapter
            .fetch_tokens_metadata(addresses)
            .await
            .context("Could not fetch token metadata from the chain adapter")?;

        let mut pools = HashMap::new();
        for pool in resolved {
            let (Some(metadata_a), Some(metadata_b)) =
                (metadata.get(&pool.token_a), metadata.get(&pool.token_b))
            else {
                continue;
            };
            let priceable = self.build_priceable_pool(pool, metadata_a, metadata_b)?;
            pools.insert(priceable.id, priceable);
        }

        Ok(pools)
    }

    fn build_priceable_pool(
        &self,
        pool: ResolvedPool,
        metadata_a: &Token,
        metadata_b: &Token,
    ) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
        let decimals_a = metadata_a.decimals;
        let decimals_b = metadata_b.decimals;

        let token1_price = sqrt_price_to_price(
            pool.sqrt_price,
            SQRT_PRICE_FRACTION_BITS,
            decimals_a,
            decimals_b,
        )
        .with_context(|| format!("Could not derive price for pool {}", pool.id))?;

        let fee = match self.fee_unit {
            Some(fee_unit) => Some(
                pool.fee_rate
                    .to_string()
                    .parse::<f64>()
                    .with_context(|| format!("Could not convert fee rate {} to f64", pool.fee_rate))?
                    / fee_unit as f64,
            ),
            None => None,
        };

        Ok(PriceableAmmPool {
            id: pool.id,
            dex: self.dex.clone(),
            amm: Amm::Cetus,
            liquidity_type: AmmPoolLiquidityType::Concentrated,
            liquidity: pool.liquidity,
            tokens: vec![
                PriceableToken {
                    address: pool.token_a,
                    decimals: decimals_a,
                    symbol: metadata_a.symbol.clone(),
                    name: metadata_a.name.clone(),
                    tvl: humanize_u256(pool.reserve_a, decimals_a as u8)?,
                    token0_price: 1.0,
                },
                PriceableToken {
                    address: pool.token_b,
                    decimals: decimals_b,
                    symbol: metadata_b.symbol.clone(),
                    name: metadata_b.name.clone(),
                    tvl: humanize_u256(pool.reserve_b, decimals_b as u8)?,
                    token0_price: 1.0 / token1_price,
                },
            ],
            fee,
        })
    }
}

fn parse_pool_coin_types(repr: &str) -> Option<(String, String)> {
    let start = repr.find('<')?;
    let end = repr.rfind('>')?;
    if end <= start + 1 {
        return None;
    }
    let inner = &repr[start + 1..end];

    let mut depth = 0i32;
    let mut split = None;
    for (index, character) in inner.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                split = Some(index);
                break;
            }
            _ => {}
        }
    }

    let split = split?;
    Some((
        inner[..split].trim().to_string(),
        inner[split + 1..].trim().to_string(),
    ))
}

// Drops pools without readable contents or with zero liquidity, so we never
// fetch metadata for dead pools.
fn resolve_pool(object: gql::PoolObject) -> anyhow::Result<Option<ResolvedPool>> {
    let Some(move_object) = object.as_move_object else {
        return Ok(None);
    };
    let Some(contents) = move_object.contents else {
        return Ok(None);
    };
    let (Some(move_type), Some(json)) = (contents.type_, contents.json) else {
        return Ok(None);
    };

    let liquidity = json.liquidity.0;
    if liquidity.is_zero() {
        return Ok(None);
    }

    let (coin_type_a, coin_type_b) = parse_pool_coin_types(&move_type.repr)
        .with_context(|| format!("Could not parse coin types from pool type {}", move_type.repr))?;
    let token_a: Address = coin_type_a
        .parse()
        .with_context(|| format!("Could not parse coin type {coin_type_a} to an address"))?;
    let token_b: Address = coin_type_b
        .parse()
        .with_context(|| format!("Could not parse coin type {coin_type_b} to an address"))?;
    let id: AmmPoolId = object
        .address
        .0
        .parse::<Address>()
        .with_context(|| format!("Could not parse pool id {}", object.address.0))?
        .into();

    Ok(Some(ResolvedPool {
        id,
        token_a,
        token_b,
        reserve_a: json.coin_a.0,
        reserve_b: json.coin_b.0,
        liquidity,
        sqrt_price: json.current_sqrt_price.0,
        fee_rate: json.fee_rate.0,
    }))
}

// Paginates every on-chain Cetus pool object of the given type, dropping dead or
// unreadable ones. Isolated as a free function so the network-bound enumeration
// can be exercised without DB, chain-adapter, or coin-metadata resolution.
async fn enumerate_pools(
    client: &GqlClient,
    pool_type: &str,
) -> anyhow::Result<Vec<ResolvedPool>> {
    let mut resolved = vec![];
    let mut cursor = None;
    loop {
        let Some(connection) = client
            .query(gql::PoolsByTypeQuery::build(gql::PoolsByTypeVariables {
                filter: gql::ObjectFilter {
                    owner: None,
                    owner_kind: None,
                    type_: Some(pool_type.to_string()),
                },
                cursor: cursor.clone(),
            }))
            .await
            .context("Could not enumerate Cetus pools by type")?
            .objects
        else {
            break;
        };

        for object in connection.nodes {
            if let Some(pool) = resolve_pool(object)? {
                resolved.push(pool);
            }
        }

        if !connection.page_info.has_next_page {
            break;
        }
        cursor = connection.page_info.end_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(resolved)
}

#[async_trait::async_trait]
impl DataSource for CetusPriceableSuiClient {
    async fn ready(&self, _timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        // Pools are read live from the chain, so this source is always current.
        Ok(true)
    }
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for CetusPriceableSuiClient {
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

        let keys = ids
            .iter()
            .map(|id| gql::ObjectKey {
                address: gql::SuiAddress(id.encode_hex_with_prefix()),
                at_checkpoint: None,
                root_version: None,
                version: None,
            })
            .collect();

        let objects = self
            .gql
            .query(gql::PoolsByIdsQuery::build(gql::PoolsByIdsVariables { keys }))
            .await
            .context("Could not fetch Cetus pools by ids")?
            .multi_get_objects;

        let mut resolved = vec![];
        for object in objects.into_iter().flatten() {
            if let Some(pool) = resolve_pool(object)? {
                resolved.push(pool);
            }
        }

        self.build_pools_with_metadata(resolved).await
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let addresses: HashSet<Address> = addresses.into_iter().collect();

        let resolved = enumerate_pools(&self.gql, &self.pool_type)
            .await?
            .into_iter()
            .filter(|pool| {
                addresses.contains(&pool.token_a) || addresses.contains(&pool.token_b)
            })
            .collect();

        self.build_pools_with_metadata(resolved).await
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

        // Snapshot liquidity is stale (the indexer keeps deltas in liquidity_events
        // rather than folding them back), so reconstruct the current value per
        // position before grouping by owner.
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT p.owner,
                    p.liquidity + COALESCE((
                        SELECT SUM(le.liquidity_delta)
                        FROM liquidity_events le
                        WHERE le.chain_id = p.chain_id
                            AND le.pool_id = p.pool_id
                            AND le.position_id = p.id
                    ), 0) AS current_liquidity
                FROM positions p
                WHERE p.chain_id = $1 AND p.pool_id = $2 AND p.owner = ANY($3)",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch active liquidity for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        for row in rows {
            let current: I256 = row.try_get("current_liquidity")?;
            if current > I256::ZERO {
                let owner: Address = row.try_get("owner")?;
                *liquidity.entry(owner).or_insert(U256::ZERO) += U256::try_from(current)?;
            }
        }

        Ok(liquidity)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    const TESTNET_GRAPHQL_URL: &str = "https://graphql.testnet.sui.io/graphql";
    // 0x5372...db8::pool::Pool — the Cetus pool object type on Sui testnet.
    const TESTNET_POOL_TYPE: &str =
        "0x5372d555ac734e272659136c2a0cd3227f9b92de67c80dc11250307268af2db8::pool::Pool";

    // Network test against live Sui testnet GraphQL. Exercises only pool
    // enumeration — before any coin-metadata or price resolution — to isolate
    // whether the all-pools fetch hangs in the GraphQL step.
    #[tokio::test]
    async fn test_fetch_all_pools_testnet() {
        let client = GqlClient::new(TESTNET_GRAPHQL_URL).expect("could not build gql client");
        let pools = enumerate_pools(&client, TESTNET_POOL_TYPE)
            .await
            .expect("enumeration failed");
        println!("enumerated {} cetus pools on sui testnet", pools.len());
        assert!(!pools.is_empty());
    }
}
