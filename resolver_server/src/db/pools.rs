use std::collections::{HashMap, HashSet};

use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType, chain_type::ChainType,
};
use metrom_resolver_commons::{AmmPool, TokenWithAddress};
use tokio_postgres::types::Type;

use super::Db;

const MAX_VARCHAR_LEN: usize = 64;

impl Db {
    pub async fn read_amm_pools(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        ids: &HashSet<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, AmmPool>> {
        let ids: Vec<&AmmPoolId> = ids.iter().collect();
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    p.id,
                    p.dex,
                    p.amm,
                    p.liquidity_type,
                    p.fee,
                    t.address AS token_address,
                    t.decimals AS token_decimals,
                    t.symbol AS token_symbol,
                    t.name AS token_name
                FROM amm_pools p 
                    JOIN amm_pool_tokens pt ON p.chain_type = pt.chain_type
                        AND p.chain_id = pt.chain_id
                        AND p.id = pt.pool_id
                    JOIN tokens t ON pt.chain_type = t.chain_type
                        AND pt.chain_id = t.chain_id
                        AND pt.token_address = t.address
                WHERE p.chain_type = $1
                    AND p.chain_id = $2
                    AND p.id IN (SELECT UNNEST($3::BYTEA[]))",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let mut pools = HashMap::new();
        for row in rows {
            let id = row.try_get("id")?;

            pools
                .entry(id)
                .or_insert(AmmPool {
                    dex: row.try_get("dex")?,
                    amm: row.try_get("amm")?,
                    liquidity_type: row.try_get("liquidity_type")?,
                    tokens: vec![],
                    fee: row.try_get("fee")?,
                    usd_tvl: None,   // this will have to be filled from other venues
                    liquidity: None, // this will have to be filled from other venues
                })
                .tokens
                .push(TokenWithAddress {
                    address: row.try_get("token_address")?,
                    decimals: row.try_get("token_decimals")?,
                    symbol: row.try_get("token_symbol")?,
                    name: row.try_get("token_name")?,
                    extension: None,
                });
        }

        Ok(pools)
    }

    pub async fn write_amm_pools(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        pools: HashMap<AmmPoolId, AmmPool>,
    ) -> anyhow::Result<(u64, u64)> {
        #[derive(Default)]
        struct InsertPoolsParams {
            ids: Vec<AmmPoolId>,
            dexes: Vec<String>,
            amms: Vec<Amm>,
            liquidity_types: Vec<AmmPoolLiquidityType>,
            fees: Vec<Option<f64>>,
        }

        #[derive(Default)]
        struct InsertPoolTokensParams {
            pool_ids: Vec<AmmPoolId>,
            token_addresses: Vec<Address>,
        }

        #[derive(Default)]
        struct InsertTokensParams {
            addresses: Vec<Address>,
            name: Vec<String>,
            symbols: Vec<String>,
            decimals: Vec<i32>,
        }

        #[derive(Default)]
        struct InsertParams {
            pools: InsertPoolsParams,
            pool_tokens: InsertPoolTokensParams,
            tokens: InsertTokensParams,
        }

        let insert_params =
            pools
                .into_iter()
                .fold(InsertParams::default(), |mut acc, (id, pool)| {
                    acc.pools.ids.push(id);
                    acc.pools.dexes.push(pool.dex.clone());
                    acc.pools.amms.push(pool.amm);
                    acc.pools.liquidity_types.push(pool.liquidity_type);
                    acc.pools.fees.push(pool.fee);

                    for mut token in pool.tokens {
                        acc.pool_tokens.pool_ids.push(id);
                        acc.pool_tokens.token_addresses.push(token.address);

                        token.name.truncate(MAX_VARCHAR_LEN);
                        token.symbol.truncate(MAX_VARCHAR_LEN);

                        acc.tokens.addresses.push(token.address);
                        acc.tokens.name.push(token.name);
                        acc.tokens.symbols.push(token.symbol);
                        acc.tokens.decimals.push(token.decimals);
                    }
                    acc
                });

        let mut client = self.0.get().await?;
        let transaction = client.transaction().await?;

        let inserted_pools = transaction
            .execute(
                "INSERT INTO amm_pools(chain_type, chain_id, id, dex, amm, liquidity_type, fee)
                SELECT $1, $2, id, dex, amm, liquidity_type, fee
                FROM UNNEST($3::BYTEA[], $4::VARCHAR[], $5::VARCHAR[], $6::VARCHAR[], $7::DOUBLE PRECISION[])
                AS t(id, dex, amm, liquidity_type, fee)
                ON CONFLICT (chain_type, chain_id, id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &insert_params.pools.ids,
                    &insert_params.pools.dexes,
                    &insert_params.pools.amms,
                    &insert_params.pools.liquidity_types,
                    &insert_params.pools.fees,
                ],
            )
            .await?;

        let inserted_tokens = transaction
            .execute(
                "INSERT INTO tokens(chain_type, chain_id, address, name, symbol, decimals)
                SELECT $1, $2, address, name, symbol, decimals
                FROM UNNEST($3::BYTEA[], $4::VARCHAR[], $5::VARCHAR[], $6::INTEGER[])
                AS t(address, name, symbol, decimals)
                ON CONFLICT (chain_type, chain_id, address) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &insert_params.tokens.addresses,
                    &insert_params.tokens.name,
                    &insert_params.tokens.symbols,
                    &insert_params.tokens.decimals,
                ],
            )
            .await?;

        transaction
            .execute(
                "INSERT INTO amm_pool_tokens(chain_type, chain_id, pool_id, token_address)
                SELECT $1, $2, pool_id, token_address
                FROM UNNEST($3::BYTEA[], $4::BYTEA[])
                AS t(pool_id, token_address)
                ON CONFLICT (chain_type, chain_id, pool_id, token_address) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &insert_params.pool_tokens.pool_ids,
                    &insert_params.pool_tokens.token_addresses,
                ],
            )
            .await?;

        transaction.commit().await?;

        Ok((inserted_pools, inserted_tokens))
    }
}
