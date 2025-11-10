use std::{collections::HashSet, sync::Arc};

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

pub struct AaveTokenInfo {
    pub chain_id: i32,
    pub reserve_pool: Address,
    pub reserve_token: Address,
    pub underlying: Address,
    pub debt: bool,
}

impl Db {
    pub async fn get_aave_token_info(
        &self,
        chain_id: i32,
        reserve_pool: Address,
        a_or_v_token: Address,
    ) -> anyhow::Result<AaveTokenInfo> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    token,
                    v_token
                FROM reserves
                WHERE chain_id = $1
                    AND \"pool\" = $2
                    AND (a_token = $3 OR v_token = $3)",
                &[&chain_id, &reserve_pool, &a_or_v_token],
            )
            .await?;

        let reserve_token: Address = row.try_get("token")?;

        let reserve_v_token: Address = row.try_get("v_token")?;
        let debt = a_or_v_token == reserve_v_token;

        Ok(AaveTokenInfo {
            chain_id,
            reserve_pool,
            reserve_token,
            underlying: reserve_token,
            debt,
        })
    }

    pub async fn ensure_tokens_exist(
        &self,
        chain_adapter_client: Arc<ChainAdapterClient>,
        chain_id: i32,
        addresses: Vec<Address>,
    ) -> anyhow::Result<()> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT UNNEST($2::BYTEA[]) AS \"address\"
                EXCEPT
                SELECT \"address\" FROM tokens WHERE chain_id = $1",
                &[(&chain_id, Type::INT4), (&addresses, Type::BYTEA_ARRAY)],
            )
            .in_current_span()
            .await?;

        let mut non_existing_addresses = HashSet::new();
        for row in rows {
            non_existing_addresses.insert(row.try_get("address")?);
        }

        if non_existing_addresses.is_empty() {
            return Ok(());
        }

        let tokens = chain_adapter_client
            .fetch_tokens_metadata(non_existing_addresses.clone())
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch tokens metadata from adapter for addresses {non_existing_addresses:?}"
                )
            })?;

        struct InsertTokensParams {
            pub ids: Vec<Address>,
            pub symbols: Vec<String>,
            pub names: Vec<String>,
            pub decimals: Vec<i32>,
        }

        let InsertTokensParams {
            ids,
            symbols,
            names,
            decimals,
        } = tokens.into_iter().fold(
            InsertTokensParams {
                ids: vec![],
                symbols: vec![],
                names: vec![],
                decimals: vec![],
            },
            |mut acc, (address, metadata)| {
                acc.ids.push(address);
                acc.symbols.push(metadata.symbol);
                acc.names.push(metadata.name);
                acc.decimals.push(metadata.decimals);
                acc
            },
        );

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO tokens(
                    chain_id,
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                )
                SELECT
                    $1,
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                FROM UNNEST (
                    $2::BYTEA[],
                    $3::VARCHAR[],
                    $4::VARCHAR[],
                    $5::INTEGER[]
                ) as t(
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                ) ON CONFLICT DO NOTHING",
                &[&chain_id, &ids, &symbols, &names, &decimals],
            )
            .in_current_span()
            .await
            .context("Could not insert tokens in the datdabase")?;

        Ok(())
    }
}
