use alloy::primitives::{Address, B256};
use tokio_postgres::types::Type;

use crate::types::positions::{
    AmmPoolLiquidityPosition, LiquityV2CollateralPosition, LiquityV2DebtPosition,
};

use super::{Db, ReadDbError};

impl Db {
    pub async fn get_campaign_amm_pool_liquidity_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<AmmPoolLiquidityPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    direct,
                    liquidity,
                    lower_tick,
                    upper_tick
                FROM amm_pool_liquidity_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(AmmPoolLiquidityPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                liquidity: row.try_get("liquidity").map_err(ReadDbError::Extract)?,
                direct: row.try_get("direct").map_err(ReadDbError::Extract)?,
                lower_tick: row.try_get("lower_tick").map_err(ReadDbError::Extract)?,
                upper_tick: row.try_get("upper_tick").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_liquity_v2_debt_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<LiquityV2DebtPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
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
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(LiquityV2DebtPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                debt: row.try_get("debt").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_liquity_v2_collateral_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<LiquityV2CollateralPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    token_address,
                    deposited
                FROM liquity_v2_collateral_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(LiquityV2CollateralPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                token_address: Address(row.try_get("token_address").map_err(ReadDbError::Extract)?),
                deposited: row.try_get("deposited").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }
}
