use std::collections::{HashMap, HashSet};

use alloy::primitives::{Address, FixedBytes};
use metrom_resolver_commons::Token;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError, WriteDbError};

impl Db {
    pub async fn read_tokens(
        &self,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> Result<HashMap<Address, Token>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT address, decimals, symbol, name
                FROM tokens
                WHERE chain_id = $1
                    AND address IN (SELECT * FROM UNNEST($2::BYTEA[]))",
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

        let mut tokens = HashMap::new();
        for row in rows.into_iter() {
            let address = Address(row.try_get("address").map_err(ReadDbError::Deserialize)?);
            tokens.insert(
                address,
                Token {
                    decimals: row.try_get("decimals").map_err(ReadDbError::Deserialize)?,
                    symbol: row.try_get("symbol").map_err(ReadDbError::Deserialize)?,
                    name: row.try_get("name").map_err(ReadDbError::Deserialize)?,
                },
            );
        }

        Ok(tokens)
    }

    pub async fn write_tokens(
        &self,
        chain_id: i32,
        tokens: HashMap<Address, Token>,
    ) -> Result<u64, WriteDbError> {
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

        self
            .0
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO tokens(chain_id, address, name, symbol, decimals)
                SELECT * FROM UNNEST($1::INTEGER[], $2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::INTEGER[])
                ON CONFLICT DO NOTHING",
                &[&chain_ids, &addresses, &names, &symbols, &decimals],
            )
            .await
            .map_err(WriteDbError::Write)
    }
}
