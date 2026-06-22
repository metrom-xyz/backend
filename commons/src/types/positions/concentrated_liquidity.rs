use alloy::primitives::{Bytes, U256};
use anyhow::Context;

use crate::{
    constants::U256_Q32,
    types::{
        address::Address,
        amm::Amm,
        positions::{Position, Positions},
    },
    utils::uniswap_v3_concentrated_liquidity_token_tvls,
};

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct ConcentratedAmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub tokenized_vault_id: Option<Bytes>,
}

impl Position for ConcentratedAmmPoolLiquidityPosition {
    fn id(&self) -> Bytes {
        self.id.clone()
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn tokenized_vault_id(&self) -> Option<Bytes> {
        self.tokenized_vault_id.clone()
    }
}

impl ConcentratedAmmPoolLiquidityPosition {
    pub fn token_tvls(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x: U256,
    ) -> anyhow::Result<Option<(U256, U256)>> {
        // TODO: might implement this for Carbon and Hyperion too?
        Ok(match amm {
            Amm::AlgebraIntegral
            | Amm::UniswapV3
            | Amm::PancakeV3
            | Amm::Velodrome
            | Amm::Izumi
            | Amm::Hyperion
            | Amm::Thala
            | Amm::UniswapV4
            | Amm::Orca
            | Amm::Cetus => Some(
                uniswap_v3_concentrated_liquidity_token_tvls(self.lower_tick, self.upper_tick, self.liquidity, current_pool_tick, current_pool_sqrt_price_x)
                    .context("Could not get concentrated position's token TVLs using the Uniswap v3 algorithm")?
            ),
            Amm::Croc => {
                // Croc works with Q64.64 values, while the function expects Q64.96 values, so we do some scaling here
                Some(uniswap_v3_concentrated_liquidity_token_tvls(self.lower_tick, self.upper_tick, self.liquidity, current_pool_tick, current_pool_sqrt_price_x * U256_Q32)
                    .context("Could not get concentrated position's token TVLs using the Uniswap v3 algorithm for Croc")?)
            },
            Amm::Nuri
            | Amm::Carbon
            | Amm::Curve
            | Amm::BalancerV3
            | Amm::Lithos
            | Amm::Stabull  => None
        })
    }
}

pub type ConcentratedAmmPoolLiquidityPositions = Positions<ConcentratedAmmPoolLiquidityPosition>;

#[cfg(test)]
mod test {
    use std::str::FromStr;

    use crate::types::positions::tokenized_vault::TokenizedVaultPosition;

    use super::*;

    #[test]
    fn test_insert_base_liquidity_position() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let id = Bytes::from_str("0x01").unwrap();

        let standalone_position = ConcentratedAmmPoolLiquidityPosition {
            id: id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            tokenized_vault_id: None,
        };
        positions.insert_base_position(standalone_position.clone());

        assert_eq!(positions.standalone.get(&id).unwrap(), &standalone_position);
        assert_eq!(
            positions.base_position_by_id(&id).unwrap(),
            &standalone_position
        );

        let id = Bytes::from_str("0x02").unwrap();
        let tokenized_vault_id = Bytes::from_str("0x03").unwrap();
        let tokenized_vault_underlying_position = ConcentratedAmmPoolLiquidityPosition {
            id: id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            tokenized_vault_id: Some(tokenized_vault_id.clone()),
        };
        positions.insert_base_position(tokenized_vault_underlying_position.clone());

        assert_eq!(positions.standalone.get(&id), None);
        assert_eq!(
            positions
                .tokenized_vaults
                .get_mut(&tokenized_vault_id)
                .unwrap()
                .underlying_position_by_id(&id)
                .unwrap(),
            &tokenized_vault_underlying_position
        );
        assert_eq!(
            positions.base_position_by_id(&id).unwrap(),
            &tokenized_vault_underlying_position
        );
    }

    #[test]
    fn test_insert_tokenized_vault() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let underlying_position_id = Bytes::from_str("0x0122").unwrap();
        let tokenized_vault_owner = Address::random();
        let tokenized_vault_id = Bytes::from_str("0x01234501").unwrap();

        let underlying_position = ConcentratedAmmPoolLiquidityPosition {
            id: underlying_position_id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            tokenized_vault_id: Some(tokenized_vault_id.clone()),
        };
        positions.insert_base_position(underlying_position.clone());

        let mut tokenized_vault_position = TokenizedVaultPosition {
            owner: tokenized_vault_owner,
            shares: U256::ZERO,
            vault_id: Bytes::from_str("0x012345").unwrap(),
        };
        assert!(
            positions
                .insert_tokenized_vault_position(tokenized_vault_position.clone())
                .is_err()
        );

        tokenized_vault_position.vault_id = tokenized_vault_id.clone();
        positions
            .insert_tokenized_vault_position(tokenized_vault_position.clone())
            .unwrap();

        let tokenized_vault = positions
            .tokenized_vault_by_id(&tokenized_vault_id)
            .unwrap();

        assert_eq!(
            tokenized_vault
                .underlying_position_by_id(&underlying_position_id)
                .unwrap(),
            &underlying_position
        );
        assert_eq!(
            tokenized_vault
                .position_by_id(&tokenized_vault_owner)
                .unwrap(),
            &tokenized_vault_position
        );
    }
}
