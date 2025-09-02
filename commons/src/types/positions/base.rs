use alloy::primitives::{Bytes, I256, U256};

use crate::{
    constants::{I256_1_000_000, U256_1_000_000},
    types::{
        address::Address,
        positions::{Positions, TokenizedVaultPosition, TokenizedVaultPositionExt},
    },
};

#[derive(Debug)]
pub struct BaseWeightedPosition {
    pub id: Bytes,
    pub owner: Address,
    virtual_weight: U256, // this is adjusted from the real weight to never be negative
    weight: I256,
    pub tokenized_vault_id: Option<Bytes>,
}

impl BaseWeightedPosition {
    pub fn new_maybe_negative(
        id: Bytes,
        owner: Address,
        weight: I256,
        tokenized_vault_id: Option<Bytes>,
    ) -> Self {
        Self {
            id,
            owner,
            virtual_weight: if weight <= I256::ZERO {
                U256::ZERO
            } else {
                weight.try_into().unwrap() // safe to unwrap here
            },
            weight,
            tokenized_vault_id,
        }
    }

    pub fn new_non_negative(
        id: Bytes,
        owner: Address,
        weight: U256,
        tokenized_vault_id: Option<Bytes>,
    ) -> Self {
        Self {
            id,
            owner,
            virtual_weight: weight,
            weight: I256::from_raw(weight),
            tokenized_vault_id,
        }
    }

    pub fn virtual_weight(&self) -> U256 {
        self.virtual_weight
    }

    pub fn weight(&self) -> I256 {
        self.weight
    }

    pub fn apply_weight_delta_allowing_negative_weight(&mut self, delta: I256) {
        self.weight += delta;
        self.virtual_weight = if self.weight >= I256::ZERO {
            self.weight.try_into().unwrap() // safe to unwrap here
        } else {
            U256::ZERO
        };
    }

    pub fn apply_weight_delta_no_negative_weight(&mut self, delta: I256) -> anyhow::Result<()> {
        let new_weight = self.weight + delta;
        if new_weight < I256::ZERO {
            anyhow::bail!(
                "Negative weight after applying {} delta to position with id {} owned by {} (was {}, now {})",
                delta,
                self.id,
                self.owner,
                self.weight,
                new_weight
            );
        }

        self.weight = new_weight;
        self.virtual_weight = if self.weight >= I256::ZERO {
            self.weight.try_into().unwrap() // safe to unwrap here
        } else {
            U256::ZERO
        };

        Ok(())
    }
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
        let owner_bytes: Bytes = tokenized_vault_position.owner.into();

        Self {
            id: [tokenized_vault_position.vault_id.clone(), owner_bytes]
                .concat()
                .into(),
            owner: tokenized_vault_position.owner,
            virtual_weight: self.virtual_weight * weight_contribution / U256_1_000_000,
            // the from_raw call can overflow, but it's reasonably safe as it supports values up to 2^255 - 1
            weight: self.weight * I256::from_raw(weight_contribution) / I256_1_000_000,
            tokenized_vault_id: None,
        }
    }
}

pub type BaseWeightedPositions = Positions<BaseWeightedPosition>;
