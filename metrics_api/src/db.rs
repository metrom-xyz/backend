use std::collections::HashMap;

use alloy::primitives::U256;
use metrom_commons::{
    db::{self, DbConnectError},
    types::{ByChainTypeAndId, address::Address},
};

pub struct Amounts {
    pub distributed: U256,
    pub recovered: U256,
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }

    pub async fn get_token_distributions_across_chains(
        &self,
    ) -> anyhow::Result<ByChainTypeAndId<HashMap<Address, Amounts>>> {
        let rows = self
            .0
            .get()
            .await?
            .query(
                "SELECT
                    chain_type,
                    chain_id,
                    token_address,
                    SUM(amount) AS distributed,
                    SUM(CASE WHEN account = '\\x0000000000000000000000000000000000000000' THEN amount ELSE 0 END) AS recovered
                FROM claims
                GROUP BY chain_type, chain_id, token_address",
                &[],
            )
            .await?;

        let mut out: ByChainTypeAndId<HashMap<Address, Amounts>> = HashMap::new();

        for row in rows.into_iter() {
            out.entry(row.try_get("chain_type")?)
                .or_default()
                .entry(row.try_get("chain_id")?)
                .or_default()
                .insert(
                    row.try_get("token_address")?,
                    Amounts {
                        distributed: row.try_get("distributed")?,
                        recovered: row.try_get("distributed")?,
                    },
                );
        }

        Ok(out)
    }
}
