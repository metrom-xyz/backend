mod base;
mod bridged;
mod concentrated_liquidity;
mod mixed;

use std::collections::HashMap;

use alloy::primitives::{Bytes, U256};

pub use concentrated_liquidity::{
    ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
};

pub use base::{BaseWeightedPosition, BaseWeightedPositions};

pub use mixed::MixedAmmPoolLiquidityPositions;

pub use bridged::{BridgedWeightedPosition, BridgedWeightedPositions};

use crate::{constants::U256_1_000_000, types::address::Address};

pub trait TokenizedVaultPositionExt {
    fn id(&self) -> &Bytes;

    fn vault_id(&self) -> Option<&Bytes>;

    fn resolved(
        &self,
        tokenized_vault_position: &TokenizedVaultPosition,
        weight_contribution: U256,
    ) -> Self;
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct TokenizedVaultPosition {
    pub owner: Address,
    pub shares: U256,
    pub vault_id: Bytes,
}

#[derive(Debug)]
pub struct TokenizedVault<P: TokenizedVaultPositionExt> {
    pub underlying_positions: HashMap<Bytes, P>,
    pub positions: HashMap<Address, TokenizedVaultPosition>,
}

impl<P: TokenizedVaultPositionExt> Default for TokenizedVault<P> {
    fn default() -> Self {
        Self {
            underlying_positions: HashMap::new(),
            positions: HashMap::new(),
        }
    }
}

impl<P: TokenizedVaultPositionExt> TokenizedVault<P> {
    pub fn insert_underlying_position(&mut self, position: P) {
        self.underlying_positions
            .insert(position.id().clone(), position);
    }

    pub fn insert_position(&mut self, position: TokenizedVaultPosition) {
        self.positions.insert(position.owner, position);
    }

    pub fn underlying_position_by_id(&mut self, id: &Bytes) -> Option<&mut P> {
        self.underlying_positions.get_mut(id)
    }

    pub fn position_by_owner(&mut self, owner: &Address) -> Option<&mut TokenizedVaultPosition> {
        self.positions.get_mut(owner)
    }
}

pub trait PositionsExt<P: TokenizedVaultPositionExt> {
    fn resolved(&mut self) -> Vec<&P>;
}

#[derive(Debug)]
pub struct Positions<P: TokenizedVaultPositionExt> {
    pub standalone: HashMap<Bytes, P>,
    pub tokenized_vaults: HashMap<Bytes, TokenizedVault<P>>,

    // used to return a references vec in the resolved_positions function
    // to avoid the borrow checker complaining
    resolved_tokenized_vault_positions: Vec<P>,
}

impl<P: TokenizedVaultPositionExt> Default for Positions<P> {
    fn default() -> Self {
        Self {
            standalone: HashMap::new(),
            tokenized_vaults: HashMap::new(),
            resolved_tokenized_vault_positions: vec![],
        }
    }
}

impl<P: TokenizedVaultPositionExt> From<Vec<P>> for Positions<P> {
    fn from(value: Vec<P>) -> Self {
        let mut out = Self::default();

        for position in value.into_iter() {
            out.insert_base(position);
        }

        out
    }
}

impl<P: TokenizedVaultPositionExt> Positions<P> {
    pub fn insert_base(&mut self, position: P) {
        if let Some(tokenized_vault_id) = position.vault_id() {
            self.tokenized_vaults
                .entry(tokenized_vault_id.clone())
                .or_default()
                .insert_underlying_position(position);
        } else {
            self.standalone.insert(position.id().clone(), position);
        }
    }

    pub fn insert_tokenized_vault(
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
            base_positions.extend(tokenized_vault.underlying_positions.into_values());
            tokenized_vault_positions.extend(tokenized_vault.positions.into_values());
        }

        (base_positions, tokenized_vault_positions)
    }
}

impl<P: TokenizedVaultPositionExt> PositionsExt<P> for Positions<P> {
    fn resolved(&mut self) -> Vec<&P> {
        let mut resolved_alm_positions = vec![];

        for tokenized_vault in self.tokenized_vaults.values() {
            let total_tokenized_vault_shares = tokenized_vault
                .positions
                .iter()
                .fold(U256::ZERO, |acc, (_, position)| acc + position.shares);

            for (_, tokenized_vault_position) in tokenized_vault.positions.iter() {
                let weight_contribution =
                    tokenized_vault_position.shares * U256_1_000_000 / total_tokenized_vault_shares;

                for (_, underlying_position) in tokenized_vault.underlying_positions.iter() {
                    resolved_alm_positions.push(
                        underlying_position.resolved(tokenized_vault_position, weight_contribution),
                    );
                }
            }
        }

        self.resolved_tokenized_vault_positions = resolved_alm_positions;

        let mut out: Vec<&P> = self.standalone.values().collect();
        out.extend(self.resolved_tokenized_vault_positions.iter());
        out
    }
}
