use std::collections::{HashMap, HashSet};

use alloy::primitives::{Address, FixedBytes};
use tokio_postgres::types::Type;

use super::Db;
use crate::types::pools::ConcentratedAmmPoolCore;

impl Db {
    #[allow(unused)]
    pub async fn read_concentrated_amm_pools(
        &self,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, ConcentratedAmmPoolCore>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT address, factory, token_0, token_1
                FROM concentrated_amm_pools
                WHERE chain_type = 'evm'
                    AND chain_id = $1
                    AND address = ANY($2::BYTEA[])",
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
            .await?;

        let mut pools = HashMap::new();
        for row in rows.into_iter() {
            pools.insert(
                Address(row.try_get("address")?),
                ConcentratedAmmPoolCore {
                    factory: Address(row.try_get("factory")?),
                    token_0: Address(row.try_get("token_0")?),
                    token_1: Address(row.try_get("token_1")?),
                },
            );
        }

        Ok(pools)
    }

    #[allow(unused)]
    pub async fn write_concentrated_amm_pools(
        &self,
        chain_id: i32,
        pools: HashMap<Address, ConcentratedAmmPoolCore>,
    ) -> anyhow::Result<u64> {
        let (chain_ids, addresses, factories, token_0s, token_1s) = pools.into_iter().fold(
            (vec![], vec![], vec![], vec![], vec![]),
            |mut params, (address, pool)| {
                params.0.push(chain_id);
                params.1.push(address.0);
                params.2.push(pool.factory.0);
                params.3.push(pool.token_0.0);
                params.4.push(pool.token_1.0);
                params
            },
        );

        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO concentrated_amm_pools(chain_type, chain_id, address, factory, token_0, token_1)
                SELECT 'evm', * FROM UNNEST($1::INTEGER[], $2::BYTEA[], $3::BYTEA[], $4::BYTEA[], $5::BYTEA[])
                ON CONFLICT DO NOTHING",
                &[&chain_ids, &addresses, &factories, &token_0s, &token_1s],
            )
            .await?)
    }
}
