use alloy::primitives::{
    map::{HashMap, HashSet},
    Address, FixedBytes,
};
use tokio_postgres::{types::Type, Row};

use crate::resolvers::pools::{Pool, PoolToken};

use super::{Db, ReadDbError, WriteDbError};

impl TryFrom<Row> for Pool {
    type Error = tokio_postgres::Error;

    fn try_from(value: Row) -> Result<Self, Self::Error> {
        Ok(Pool {
            amm: value.try_get("amm")?,
            token0: PoolToken {
                address: Address(value.try_get("t0_address")?),
                decimals: value.try_get("t0_decimals")?,
                symbol: value.try_get("t0_symbol")?,
                name: value.try_get("t0_name")?,
            },
            token1: PoolToken {
                address: Address(value.try_get("t1_address")?),
                decimals: value.try_get("t1_decimals")?,
                symbol: value.try_get("t1_symbol")?,
                name: value.try_get("t1_name")?,
            },
            fee: value.try_get("fee")?,
        })
    }
}

impl Db {
    pub async fn read_pools(
        &self,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> Result<HashMap<Address, Pool>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    p.address,   
                    p.amm,
                    p.fee,
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t0.symbol AS t0_symbol,
                    t0.name AS t0_name,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    t1.symbol AS t1_symbol,
                    t1.name AS t1_name
                FROM pools p 
                    JOIN tokens t0 ON p.token0_address = t0.address
                    JOIN tokens t1 ON p.token1_address = t1.address
                WHERE p.chain_id = $1
                    AND p.address IN (SELECT UNNEST($2::bytea[]))",
                &[
                    (&chain_id, Type::INT4),
                    (
                        &addresses
                            .into_iter()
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
            let pool: Pool = row.try_into().map_err(ReadDbError::Deserialize)?;
            pools.insert(address, pool);
        }

        Ok(pools)
    }

    pub async fn write_pools(
        &self,
        chain_id: i32,
        pools: HashMap<Address, Pool>,
    ) -> Result<u64, WriteDbError> {
        let (chain_ids, addresses, amms, token0_addresses, token1_addresses, fees) =
            pools.into_iter().fold(
                (vec![], vec![], vec![], vec![], vec![], vec![]),
                |mut acc, (address, pool)| {
                    acc.0.push(chain_id);
                    acc.1.push(address.0);
                    acc.2.push(pool.amm);
                    acc.3.push(pool.token0.address.0);
                    acc.4.push(pool.token1.address.0);
                    acc.5.push(pool.fee);
                    acc
                },
            );

        self
            .0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO pools(chain_id, address, amm, token0_address, token1_address, fee)
                SELECT * FROM UNNEST($1::INTEGER[], $2::BYTEA[], $3::VARCHAR[], $4::BYTEA[], $5::BYTEA[], $6::DOUBLE PRECISION[])
                ON CONFLICT DO NOTHING",
                &[&chain_ids, &addresses, &amms, &token0_addresses, &token1_addresses, &fees],
            )
            .await
            .map_err(WriteDbError::Write)
    }
}
