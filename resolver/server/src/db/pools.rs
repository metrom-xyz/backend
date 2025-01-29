use std::collections::{HashMap, HashSet};

use alloy::primitives::{Address, FixedBytes};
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
    ) -> Result<u64, WriteDbError> {
        let (pool_addresses, dexes, amms, fees) = pools.iter().fold(
            (vec![], vec![], vec![], vec![]),
            |mut acc, (address, pool)| {
                acc.0.push(address.0);
                acc.1.push(pool.dex.clone());
                acc.2.push(pool.amm);
                acc.3.push(pool.fee);
                acc
            },
        );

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
                &[&chain_id, &pool_addresses, &dexes, &amms, &fees],
            )
            .await
            .map_err(WriteDbError::Write)?;

        for (address, pool) in pools.iter() {
            let token_addresses: Vec<FixedBytes<20>> =
                pool.tokens.iter().map(|token| token.address.0).collect();

            transaction
                .execute(
                    "INSERT INTO amm_pool_tokens(chain_id, pool_address, token_address)
                    SELECT $1, $2, token_address FROM UNNEST($3::BYTEA[]) AS t(token_address)
                    ON CONFLICT DO NOTHING",
                    &[&chain_id, &address.0, &token_addresses],
                )
                .await
                .map_err(WriteDbError::Write)?;
        }

        transaction.commit().await.map_err(WriteDbError::Write)?;

        Ok(inserted_pools)
    }
}
