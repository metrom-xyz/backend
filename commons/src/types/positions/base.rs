use alloy::primitives::{Address, Bytes, U256};

use crate::{
    constants::U256_1_000_000,
    types::positions::{Positions, TokenizedVaultPosition, TokenizedVaultPositionExt},
};

#[derive(Debug)]
pub struct BaseWeightedPosition {
    pub id: Bytes,
    pub owner: Address,
    pub weight: U256,
    pub tokenized_vault_id: Option<Bytes>,
}

impl TokenizedVaultPositionExt for BaseWeightedPosition {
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
        let owner_bytes: Bytes = tokenized_vault_position.owner.0.into();

        Self {
            id: [tokenized_vault_position.vault_id.clone(), owner_bytes]
                .concat()
                .into(),
            owner: tokenized_vault_position.owner,
            weight: self.weight * weight_contribution / U256_1_000_000,
            tokenized_vault_id: None,
        }
    }
}

pub type BaseWeightedPositions = Positions<BaseWeightedPosition>;
