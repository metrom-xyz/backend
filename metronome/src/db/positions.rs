use alloy::primitives::{Address, Bytes, B256};
use metrom_commons::types::positions::{
    AlmStrategyPosition, ConcentratedAmmPoolLiquidityPosition,
    ConcentratedAmmPoolLiquidityPositions, FullRangeAmmPoolLiquidityPosition,
    FullRangeAmmPoolLiquidityPositions, LiquityV2DebtPosition, LiquityV2DebtPositions,
};
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn get_campaign_concentrated_amm_pool_liquidity_positions(
        &self,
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
                    alm_strategy_id
                FROM concentrated_amm_pool_liquidity_positions
                WHERE chain_id = $1 AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .in_current_span()
            .await?;

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            let alm_strategy_id = row
                .try_get::<_, Option<Vec<u8>>>("alm_strategy_id")?
                .map(Bytes::from);

            positions.insert_concentrated(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner: Address(row.try_get("owner")?),
                liquidity: row.try_get("liquidity")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                alm_strategy_id,
            });
        }

        let alm_strategy_ids: Vec<Vec<u8>> = positions
            .alm_strategy_ids()
            .into_iter()
            .map(|id| id.0.to_vec())
            .collect();

        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT owner, liquidity, strategy_id
                FROM alm_strategy_positions
                WHERE chain_id = $1
                    AND campaign_id = $2
                    AND strategy_id IN (SELECT UNNEST($3::BYTEA[]))",
                &[
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                    (&alm_strategy_ids, Type::BYTEA_ARRAY),
                ],
            )
            .in_current_span()
            .await?;

        for row in rows.into_iter() {
            let alm_strategy_id: Vec<u8> = row.try_get("strategy_id")?;

            positions.insert_alm_strategy_position(AlmStrategyPosition {
                owner: Address(row.try_get("owner")?),
                liquidity: row.try_get("liquidity")?,
                strategy_id: Bytes::from(alm_strategy_id),
            })?;
        }

        Ok(positions)
    }

    pub async fn get_campaign_full_range_amm_pool_liquidity_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<FullRangeAmmPoolLiquidityPositions> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT owner, liquidity
                FROM full_range_amm_pool_liquidity_positions
                WHERE chain_id = $1 AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            positions.push(FullRangeAmmPoolLiquidityPosition {
                owner: Address(row.try_get("owner")?),
                liquidity: row.try_get("liquidity")?,
            })
        }

        Ok(positions.into())
    }

    pub async fn get_campaign_liquity_v2_debt_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<LiquityV2DebtPositions> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    debt
                FROM liquity_v2_debt_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            positions.push(LiquityV2DebtPosition {
                id: id.into(),
                owner: Address(row.try_get("owner")?),
                debt: row.try_get("debt")?,
            })
        }

        Ok(positions.into())
    }
}
