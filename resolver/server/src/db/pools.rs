use std::collections::{HashMap, HashSet};

use alloy::primitives::{Address, FixedBytes};
use metrom_commons::types::amm::Amm;
use metrom_resolver_commons::{AmmPool, TokenWithAddress};
use tokio_postgres::types::Type;

use super::{Db, ReadDbError, WriteDbError};

impl Db {
    pub async fn read_amm_pools(
        &self,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> Result<HashMap<Address, AmmPool>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    p.address,
                    p.dex,
                    p.amm,
                    p.fee,
                    t.address AS token_address,
                    t.decimals AS token_decimals,
                    t.symbol AS token_symbol,
                    t.name AS token_name
                FROM amm_pools p 
                    JOIN amm_pool_tokens pt ON
                        p.chain_id = pt.chain_id
                        AND p.address = pt.pool_address
                    JOIN tokens t ON
                        pt.chain_id = t.chain_id
                        AND pt.token_address = t.address
                WHERE p.chain_id = $1
                    AND p.address IN (SELECT UNNEST($2::BYTEA[]))",
                &[
                    (&chain_id, Type::INT4),
                    (
                        &addresses
                            .iter()
                            .map(|address| address.0)
                            .collect::<Vec<FixedBytes<20>>>(),
                        Type::BYTEA_ARRAY,
                    ),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut pools = HashMap::new();
        for row in rows.into_iter() {
            let address = Address(row.try_get("address").map_err(ReadDbError::Deserialize)?);

            pools
                .entry(address)
                .or_insert(AmmPool {
                    dex: row.try_get("dex").map_err(ReadDbError::Deserialize)?,
                    amm: row.try_get("amm").map_err(ReadDbError::Deserialize)?,
                    tokens: vec![],
                    fee: row.try_get("fee").map_err(ReadDbError::Deserialize)?,
                    usd_tvl: None, // this will have to be filled from other venues
                })
                .tokens
                .push(TokenWithAddress {
                    address: Address(
                        row.try_get("token_address")
                            .map_err(ReadDbError::Deserialize)?,
                    ),
                    decimals: row
                        .try_get("token_decimals")
                        .map_err(ReadDbError::Deserialize)?,
                    symbol: row
                        .try_get("token_symbol")
                        .map_err(ReadDbError::Deserialize)?,
                    name: row
                        .try_get("token_name")
                        .map_err(ReadDbError::Deserialize)?,
                });
        }

        Ok(pools)
    }

    pub async fn write_amm_pools(
        &self,
        chain_id: i32,
        pools: HashMap<Address, AmmPool>,
    ) -> Result<(u64, u64), WriteDbError> {
        #[derive(Default)]
        struct InsertPoolsParams {
            addresses: Vec<FixedBytes<20>>,
            dexes: Vec<String>,
            amms: Vec<Amm>,
            fees: Vec<Option<f64>>,
        }

        #[derive(Default)]
        struct InsertPoolTokensParams {
            pool_addresses: Vec<FixedBytes<20>>,
            token_addresses: Vec<FixedBytes<20>>,
        }

        #[derive(Default)]
        struct InsertTokensParams {
            addresses: Vec<FixedBytes<20>>,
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
                .iter()
                .fold(InsertParams::default(), |mut acc, (address, pool)| {
                    acc.pools.addresses.push(address.0);
                    acc.pools.dexes.push(pool.dex.clone());
                    acc.pools.amms.push(pool.amm);
                    acc.pools.fees.push(pool.fee);

                    for token in pool.tokens.iter() {
                        acc.pool_tokens.pool_addresses.push(address.0);
                        acc.pool_tokens.token_addresses.push(token.address.0);

                        acc.tokens.addresses.push(token.address.0);
                        acc.tokens.name.push(token.name.clone());
                        acc.tokens.symbols.push(token.symbol.clone());
                        acc.tokens.decimals.push(token.decimals);
                    }
                    acc
                });

        let mut client = self.0.get().await.map_err(WriteDbError::Connect)?;
        let transaction = client
            .transaction()
            .await
            .map_err(WriteDbError::Transaction)?;

        let inserted_pools = transaction
            .execute(
                "INSERT INTO amm_pools(chain_id, address, dex, amm, fee)
                SELECT $1, address, dex, amm, fee
                FROM UNNEST($2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::DOUBLE PRECISION[])
                AS t(address, dex, amm, fee)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &insert_params.pools.addresses,
                    &insert_params.pools.dexes,
                    &insert_params.pools.amms,
                    &insert_params.pools.fees,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        let inserted_tokens = transaction
            .execute(
                "INSERT INTO tokens(chain_id, address, name, symbol, decimals)
                SELECT $1, address, name, symbol, decimals
                FROM UNNEST($2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::INTEGER[])
                AS t(address, name, symbol, decimals)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &insert_params.tokens.addresses,
                    &insert_params.tokens.name,
                    &insert_params.tokens.symbols,
                    &insert_params.tokens.decimals,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        transaction
            .execute(
                "INSERT INTO amm_pool_tokens(chain_id, pool_address, token_address)
                SELECT $1, pool_address, token_address
                FROM UNNEST($2::BYTEA[], $3::BYTEA[])
                AS t(pool_address, token_address)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &insert_params.pool_tokens.pool_addresses,
                    &insert_params.pool_tokens.token_addresses,
                ],
            )
            .await
            .map_err(WriteDbError::Write)?;

        transaction.commit().await.map_err(WriteDbError::Write)?;

        Ok((inserted_pools, inserted_tokens))
    }
}
