use alloy::primitives::{Bytes, U256};
use anyhow::Context;

use crate::{
    constants::{U256_1_000_000, U256_Q32},
    types::{
        address::Address,
        amm::Amm,
        positions::{Positions, TokenizedVaultPosition, TokenizedVaultPositionExt},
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

impl TokenizedVaultPositionExt for ConcentratedAmmPoolLiquidityPosition {
    fn id(&self) -> &Bytes {
        &self.id
    }

    fn vault_id(&self) -> Option<&Bytes> {
        self.tokenized_vault_id.as_ref()
    }

    fn resolved(
        &self,
        tokenized_vault_position: &TokenizedVaultPosition,
        weight_contribution: U256,
    ) -> Self {
        let owner_bytes: Bytes = tokenized_vault_position.owner.into();

        Self {
            id: [tokenized_vault_position.vault_id.clone(), owner_bytes]
                .concat()
                .into(),
            owner: tokenized_vault_position.owner,
            lower_tick: self.lower_tick,
            upper_tick: self.upper_tick,
            liquidity: self.liquidity * weight_contribution / U256_1_000_000,
            tokenized_vault_id: None,
        }
    }
}

impl ConcentratedAmmPoolLiquidityPosition {
    pub fn token_tvls(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x: U256,
    ) -> anyhow::Result<Option<(U256, U256)>> {
        // TODO: might implement this for Carbon too?
        Ok(match amm {
            Amm::AlgebraIntegral | Amm::UniswapV3 | Amm::PancakeV3 | Amm::Velodrome | Amm::Izumi => Some(
                uniswap_v3_concentrated_liquidity_token_tvls(self.lower_tick, self.upper_tick, self.liquidity, current_pool_tick, current_pool_sqrt_price_x)
                    .context("Could not get concentrated position's token TVLs using the Uniswap v3 algorithm")?
            ),
            Amm::Croc => {
                // Croc works with Q64.64 values, while the function expects Q64.96 values, so we do some scaling here
                Some(uniswap_v3_concentrated_liquidity_token_tvls(self.lower_tick, self.upper_tick, self.liquidity, current_pool_tick, current_pool_sqrt_price_x * U256_Q32)
                    .context("Could not get concentrated position's token TVLs using the Uniswap v3 algorithm for Croc")?)
            },
            Amm::Nuri | Amm::Carbon | Amm::Curve => None
        })
    }
}

pub type ConcentratedAmmPoolLiquidityPositions = Positions<ConcentratedAmmPoolLiquidityPosition>;

#[cfg(test)]
mod test {
    use std::str::FromStr;

    use alloy::primitives::{address, ruint};

    use crate::{constants::U256_1_000_000, types::positions::PositionsExt};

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
        positions.insert_base(standalone_position.clone());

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
        positions.insert_base(tokenized_vault_underlying_position.clone());

        assert_eq!(positions.standalone.get(&id), None);
        assert_eq!(
            positions
                .tokenized_vaults
                .get(&tokenized_vault_id)
                .unwrap()
                .underlying_positions
                .get(&id)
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
        positions.insert_base(underlying_position.clone());

        let mut tokenized_vault_position = TokenizedVaultPosition {
            owner: tokenized_vault_owner,
            shares: U256::ZERO,
            vault_id: Bytes::from_str("0x012345").unwrap(),
        };
        assert!(
            positions
                .insert_tokenized_vault(tokenized_vault_position.clone())
                .is_err()
        );

        tokenized_vault_position.vault_id = tokenized_vault_id.clone();
        positions
            .insert_tokenized_vault(tokenized_vault_position.clone())
            .unwrap();

        let tokenized_vault = positions
            .tokenized_vault_by_id(&tokenized_vault_id)
            .unwrap();

        assert_eq!(
            tokenized_vault
                .underlying_positions
                .get(&underlying_position_id)
                .unwrap(),
            &underlying_position
        );
        assert_eq!(
            tokenized_vault
                .positions
                .get(&tokenized_vault_owner)
                .unwrap(),
            &tokenized_vault_position
        );
    }

    #[test]
    fn test_resolved_positions() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let first_tokenized_vault_owner =
            address!("0x0000000000000000000000000000000000000001").into();
        let second_tokenized_vault_owner =
            address!("0x0000000000000000000000000000000000000002").into();
        let tokenized_vault_id = Bytes::from_str("0x01234501").unwrap();

        let standalone_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from_str("0x01").unwrap(),
            owner: Address::random(),
            lower_tick: 10,
            upper_tick: 20,
            liquidity: U256_1_000_000,
            tokenized_vault_id: None,
        };

        // standalone position
        positions.insert_base(standalone_position.clone());

        // underlying and alm positions
        positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from_str("0x02").unwrap(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256_1_000_000,
            tokenized_vault_id: Some(tokenized_vault_id.clone()),
        });
        positions
            .insert_tokenized_vault(TokenizedVaultPosition {
                owner: first_tokenized_vault_owner,
                shares: ruint::uint!(200_000_U256),
                vault_id: tokenized_vault_id.clone(),
            })
            .unwrap();
        positions
            .insert_tokenized_vault(TokenizedVaultPosition {
                owner: second_tokenized_vault_owner,
                shares: ruint::uint!(800_000_U256),
                vault_id: tokenized_vault_id.clone(),
            })
            .unwrap();

        let resolved_positions = positions.resolved();

        assert_eq!(resolved_positions.len(), 3);
        assert_eq!(resolved_positions.first().unwrap(), &&standalone_position);

        let first_tokenized_vault_owner_bytes: Bytes = first_tokenized_vault_owner.into();
        let expected_first_owner_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from(
                [
                    tokenized_vault_id.clone(),
                    first_tokenized_vault_owner_bytes,
                ]
                .concat(),
            ),
            owner: first_tokenized_vault_owner,
            lower_tick: 0,
            upper_tick: 10,
            liquidity: ruint::uint!(200_000_U256),
            tokenized_vault_id: None,
        };

        let second_tokenized_vault_owner_bytes: Bytes = second_tokenized_vault_owner.into();
        let expected_second_owner_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from(
                [
                    tokenized_vault_id.clone(),
                    second_tokenized_vault_owner_bytes,
                ]
                .concat(),
            ),
            owner: second_tokenized_vault_owner,
            lower_tick: 0,
            upper_tick: 10,
            liquidity: ruint::uint!(800_000_U256),
            tokenized_vault_id: None,
        };

        // we do this because the alm positions are returned in pseudo-casual order apparently
        let first_alm_position = resolved_positions.get(1).unwrap();
        if first_alm_position.owner == first_tokenized_vault_owner {
            assert_eq!(first_alm_position, &&expected_first_owner_position);
            assert_eq!(
                resolved_positions.get(2).unwrap(),
                &&expected_second_owner_position
            );
        } else {
            assert_eq!(first_alm_position, &&expected_second_owner_position);
            assert_eq!(
                resolved_positions.get(2).unwrap(),
                &&expected_first_owner_position
            );
        }
    }
}
