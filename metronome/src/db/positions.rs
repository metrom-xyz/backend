use alloy::primitives::{Address, B256};
use metrom_commons::types::positions::{
    ConcentratedAmmPoolLiquidityPosition, FullRangeAmmPoolLiquidityPosition, LiquityV2DebtPosition,
};
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn get_campaign_concentrated_amm_pool_liquidity_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    direct,
                    liquidity,
                    lower_tick,
                    upper_tick
                FROM concentrated_amm_pool_liquidity_positions
                WHERE chain_id = $1 AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            positions.push(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner: Address(row.try_get("owner")?),
                liquidity: row.try_get("liquidity")?,
                direct: row.try_get("direct")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_full_range_amm_pool_liquidity_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<FullRangeAmmPoolLiquidityPosition>> {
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

        Ok(positions)
    }

    pub async fn get_campaign_liquity_v2_debt_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<LiquityV2DebtPosition>> {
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

        Ok(positions)
    }
}
