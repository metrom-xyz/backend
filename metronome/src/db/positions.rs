use alloy::primitives::{B256, Bytes};
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    positions::{
        BaseWeightedPosition, BridgedWeightedPosition, ConcentratedAmmPoolLiquidityPosition,
        ConcentratedAmmPoolLiquidityPositions, TokenizedVaultPosition,
    },
};
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn get_campaign_concentrated_amm_pool_liquidity_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    liquidity,
                    lower_tick,
                    upper_tick,
                    tokenized_vault_id
                FROM concentrated_amm_pool_liquidity_positions
                WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            let tokenized_vault_id = row
                .try_get::<_, Option<Vec<u8>>>("tokenized_vault_id")?
                .map(Bytes::from);

            positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner: row.try_get("owner")?,
                liquidity: row.try_get("liquidity")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                tokenized_vault_id,
            });
        }

        let tokenized_vault_ids: Vec<Vec<u8>> = positions
            .tokenized_vault_ids()
            .into_iter()
            .map(|id| id.0.to_vec())
            .collect();

        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT owner, shares, vault_id
                FROM tokenized_vault_positions
                WHERE chain_id = $1
                    AND campaign_id = $2
                    AND vault_id IN (SELECT UNNEST($3::BYTEA[]))",
                &[
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                    (&tokenized_vault_ids, Type::BYTEA_ARRAY),
                ],
            )
            .in_current_span()
            .await?;

        for row in rows.into_iter() {
            let tokenized_vault_id: Vec<u8> = row.try_get("vault_id")?;

            positions.insert_tokenized_vault(TokenizedVaultPosition {
                owner: row.try_get("owner")?,
                shares: row.try_get("shares")?,
                vault_id: Bytes::from(tokenized_vault_id),
            })?;
        }

        Ok(positions)
    }

    pub async fn get_campaign_base_weighted_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<BaseWeightedPosition>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT id, owner, weight
                FROM base_weighted_positions
                WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;

            positions.push(BaseWeightedPosition::new_maybe_negative(
                id.into(),
                row.try_get("owner")?,
                row.try_get("weight")?,
                None,
            ));
        }

        Ok(positions)
    }

    pub async fn get_campaign_bridged_weighted_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<BridgedWeightedPosition>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT id, owner, net_bridged, bridged_weight, base_weight
                FROM bridged_weighted_positions
                WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;

            positions.push(BridgedWeightedPosition::new(
                id.into(),
                row.try_get("owner")?,
                row.try_get("net_bridged")?,
                row.try_get("bridged_weight")?,
                row.try_get("base_weight")?,
            ));
        }

        Ok(positions)
    }

    pub async fn get_campaign_additional_whitelist(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT account
                FROM additional_whitelists
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut out = vec![];
        for row in rows.into_iter() {
            out.push(row.try_get("account")?);
        }

        Ok(out)
    }

    pub async fn get_campaign_additional_blacklist(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT account
                FROM additional_blacklists
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut out = vec![];
        for row in rows.into_iter() {
            out.push(row.try_get("account")?);
        }

        Ok(out)
    }
}
