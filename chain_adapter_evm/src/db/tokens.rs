use std::collections::{HashMap, HashSet};

use alloy::primitives::{Address, FixedBytes};
use metrom_chain_adapter_commons::Token;
use tokio_postgres::types::Type;

use super::Db;

impl Db {
    #[allow(unused)]
    pub async fn read_tokens(
        &self,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, Token>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT address, decimals, symbol, name
                FROM tokens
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

        let mut tokens = HashMap::new();
        for row in rows.into_iter() {
            tokens.insert(
                Address(row.try_get("address")?),
                Token {
                    decimals: row.try_get("decimals")?,
                    symbol: row.try_get("symbol")?,
                    name: row.try_get("name")?,
                },
            );
        }

        Ok(tokens)
    }

    #[allow(unused)]
    pub async fn write_tokens(
        &self,
        chain_id: i32,
        tokens: HashMap<Address, Token>,
    ) -> anyhow::Result<u64> {
        let (chain_ids, addresses, names, symbols, decimals) = tokens.into_iter().fold(
            (vec![], vec![], vec![], vec![], vec![]),
            |mut params, (address, token)| {
                params.0.push(chain_id);
                params.1.push(address.0);
                params
                    .2
                    .push(token.name.chars().take(64).collect::<String>());
                params
                    .3
                    .push(token.symbol.chars().take(64).collect::<String>());
                params.4.push(token.decimals);
                params
            },
        );

        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO tokens(chain_type, chain_id, address, name, symbol, decimals)
                SELECT 'evm', * FROM UNNEST($1::INTEGER[], $2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::INTEGER[])
                ON CONFLICT DO NOTHING",
                &[&chain_ids, &addresses, &names, &symbols, &decimals],
            )
            .await?)
    }
}
