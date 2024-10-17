use alloy::primitives::{
    map::{HashMap, HashSet},
    Address, FixedBytes,
};
use tokio_postgres::{types::Type, Row};

use crate::resolvers::tokens::Token;

use super::{Db, ReadDbError, WriteDbError};

impl TryFrom<Row> for Token {
    type Error = tokio_postgres::Error;

    fn try_from(value: Row) -> Result<Self, Self::Error> {
        Ok(Token {
            decimals: value.try_get("decimals")?,
            symbol: value.try_get("symbol")?,
            name: value.try_get("name")?,
        })
    }
}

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
            let token: Token = row.try_into().map_err(ReadDbError::Deserialize)?;
            tokens.insert(address, token);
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
                    .push(token.symbol.chars().take(32).collect::<String>());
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
