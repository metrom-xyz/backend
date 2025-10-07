use std::{
    collections::{HashMap, hash_map::Values},
    fmt::Debug,
};

use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;

use crate::types::{address::Address, positions::Position};

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct TokenizedVaultPosition {
    pub owner: Address,
    pub shares: U256,
    pub vault_id: Bytes,
}

#[derive(Debug)]
pub struct TokenizedVault<P: Debug> {
    id: Bytes,
    total_shares: U256,
    underlying_positions: HashMap<Bytes, P>,
    positions: HashMap<Address, TokenizedVaultPosition>,
}

impl<P: Position> TokenizedVault<P> {
    pub fn new(id: Bytes) -> Self {
        Self {
            id,
            total_shares: U256::ZERO,
            underlying_positions: HashMap::new(),
            positions: HashMap::new(),
        }
    }

    pub fn total_shares(&self) -> U256 {
        self.total_shares
    }

    pub fn position_by_id(&mut self, id: &Address) -> Option<&mut TokenizedVaultPosition> {
        self.positions.get_mut(id)
    }

    pub fn underlying_position_by_id(&mut self, id: &Bytes) -> Option<&mut P> {
        self.underlying_positions.get_mut(id)
    }

    pub fn underlying_positions_iter(&self) -> Values<'_, Bytes, P> {
        self.underlying_positions.values()
    }

    pub fn positions_iter(&self) -> Values<'_, Address, TokenizedVaultPosition> {
        self.positions.values()
    }

    pub fn insert_underlying_position(&mut self, position: P) {
        self.underlying_positions
            .insert(position.id().clone(), position);
    }

    pub fn insert_position(&mut self, position: TokenizedVaultPosition) {
        self.total_shares += position.shares;
        self.positions.insert(position.owner, position);
    }

    pub fn apply_shares_delta(&mut self, owner: Address, delta: I256) -> anyhow::Result<()> {
        if let Some(position) = self.positions.get_mut(&owner) {
            let absolute_delta: U256 = delta.abs().try_into()?;
            if delta.is_negative() {
                position.shares = position
                    .shares
                    .checked_sub(absolute_delta)
                    .with_context(|| {
                        format!(
                            "Tried to burn more than allowed on tokenized vault position for owner {owner}"
                        )
                    })?;
                self.total_shares =
                    self.total_shares
                        .checked_sub(absolute_delta)
                        .with_context(|| {
                            format!(
                                "Tried to burn more than allowed on total shares for tokenized vault with id {}",
                                self.id
                            )
                        })?;
            } else {
                position.shares += absolute_delta;
                self.total_shares += absolute_delta;
            }
        } else {
            let resolved_delta: U256 = delta.try_into().with_context(|| {
                format!("Negative delta for new tokenized vault position for owner {owner}")
            })?;

            self.total_shares += resolved_delta;
            self.insert_position(TokenizedVaultPosition {
                owner,
                shares: resolved_delta,
                vault_id: self.id.clone(),
            });
        }

        Ok(())
    }

    pub fn finalize(self) -> (Vec<P>, Vec<TokenizedVaultPosition>) {
        (
            self.underlying_positions.into_values().collect(),
            self.positions.into_values().collect(),
        )
    }
}
