mod base;
mod bridged;
mod concentrated_liquidity;
mod mixed;
mod tokenized_vault;

use std::{collections::HashMap, fmt::Debug};

use alloy::primitives::Bytes;

pub use concentrated_liquidity::{
    ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
};

pub use base::{BaseWeightedPosition, BaseWeightedPositions};

pub use mixed::MixedAmmPoolLiquidityPositions;

pub use bridged::{BridgedWeightedPosition, BridgedWeightedPositions};

pub use tokenized_vault::{TokenizedVault, TokenizedVaultPosition};

use crate::types::address::Address;

pub trait Position: Debug {
    fn id(&self) -> Bytes;

    fn owner(&self) -> Address;

    fn tokenized_vault_id(&self) -> Option<Bytes>;
}

#[derive(Debug)]
pub struct Positions<P: Position> {
    pub standalone: HashMap<Bytes, P>,
    pub tokenized_vaults: HashMap<Bytes, TokenizedVault<P>>,
}

impl<P: Position> Default for Positions<P> {
    fn default() -> Self {
        Self {
            standalone: HashMap::new(),
            tokenized_vaults: HashMap::new(),
        }
    }
}

impl<P: Position> From<Vec<P>> for Positions<P> {
    fn from(value: Vec<P>) -> Self {
        let mut out = Self::default();

        for position in value {
            out.insert_base_position(position);
        }

        out
    }
}

impl<P: Position> Positions<P> {
    pub fn insert_base_position(&mut self, position: P) {
        if let Some(vault_id) = position.tokenized_vault_id() {
            self.tokenized_vaults
                .entry(vault_id.clone())
                .or_insert(TokenizedVault::new(vault_id))
                .insert_underlying_position(position);
        } else {
            self.standalone.insert(position.id(), position);
        }
    }

    pub fn insert_tokenized_vault_position(
        &mut self,
        position: TokenizedVaultPosition,
    ) -> anyhow::Result<()> {
        if let Some(tokenized_vault) = self.tokenized_vaults.get_mut(&position.vault_id) {
            tokenized_vault.insert_position(position);
        } else {
            anyhow::bail!(
                "Tried to add a tokenized vault position for a non-registered tokenized vault with id {}",
                position.vault_id
            )
        }

        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.standalone.is_empty() && self.tokenized_vaults.is_empty()
    }

    pub fn tokenized_vault_ids(&self) -> Vec<Bytes> {
        self.tokenized_vaults.keys().cloned().collect()
    }

    pub fn base_position_by_id(&mut self, id: &Bytes) -> Option<&mut P> {
        let standalone = self.standalone.get_mut(id);
        if standalone.is_some() {
            return standalone;
        }

        for tokenized_vault in self.tokenized_vaults.values_mut() {
            let underlying = tokenized_vault.underlying_position_by_id(id);
            if underlying.is_some() {
                return underlying;
            }
        }

        None
    }

    pub fn tokenized_vault_by_id(&mut self, id: &Bytes) -> Option<&mut TokenizedVault<P>> {
        self.tokenized_vaults.get_mut(id)
    }

    pub fn finalize(self) -> (Vec<P>, Vec<TokenizedVaultPosition>) {
        let mut base_positions: Vec<P> = self.standalone.into_values().collect();
        let mut tokenized_vault_positions = vec![];

        for tokenized_vault in self.tokenized_vaults.into_values() {
            let (underlying_positions, positions) = tokenized_vault.finalize();
            base_positions.extend(underlying_positions);
            tokenized_vault_positions.extend(positions);
        }

        (base_positions, tokenized_vault_positions)
    }
}
