mod concentrated_liquidity;
mod full_range_liquidity;

use std::{collections::HashMap, fmt::Debug, marker::PhantomData};

use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use metrom_commons::{constants::U256_1_000_000, types::address::Address};

pub use concentrated_liquidity::{
    ConcentratedLiquidityAmmPoolPosition, ConcentratedLiquidityAmmPoolPositions,
};

pub use full_range_liquidity::{
    FullRangeLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPositions,
};

pub trait Position<D>: Debug {
    fn weight(&self, data: &D) -> f64;

    fn minimum_weight(&self, data: &D) -> f64;

    fn owner(&self) -> Address;

    fn last_accrued_at(&self) -> NaiveDateTime;

    fn set_last_accrued_at(&mut self, value: NaiveDateTime);

    fn fully_reset(&mut self);

    fn reset_minimum_weight(&mut self);
}

pub trait TokenizedVaultUnderlyingPosition<D>: Position<D> {
    type Delta: Copy;

    fn id(&self) -> &Bytes;

    fn vault_id(&self) -> Option<&Bytes>;

    fn is_active(&self, data: &D) -> bool;

    fn update_weight(
        &mut self,
        delta: Option<Self::Delta>,
        timestamp: NaiveDateTime,
        data: &D,
    ) -> anyhow::Result<()>;
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct BasePosition {
    pub id: Bytes,
    pub owner: Address,
    pub last_accrued_at: NaiveDateTime,
    pub weight: f64,
    pub minimum_weight: f64,
    pub tokenized_vault_id: Option<Bytes>,
}

impl<D> Position<D> for BasePosition {
    fn weight(&self, _: &D) -> f64 {
        self.weight
    }

    fn minimum_weight(&self, _: &D) -> f64 {
        self.minimum_weight
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.weight = 0.0;
        self.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.minimum_weight = self.weight;
    }
}

impl TokenizedVaultUnderlyingPosition<()> for BasePosition {
    type Delta = f64;

    fn id(&self) -> &Bytes {
        &self.id
    }

    fn vault_id(&self) -> Option<&Bytes> {
        self.tokenized_vault_id.as_ref()
    }

    fn is_active(&self, _: &()) -> bool {
        self.minimum_weight != 0.0
    }

    fn update_weight(
        &mut self,
        delta: Option<Self::Delta>,
        timestamp: NaiveDateTime,
        _: &(),
    ) -> anyhow::Result<()> {
        let previous_weight = self.weight;

        if let Some(delta) = delta {
            self.weight += delta;
        }

        if previous_weight == 0.0 && self.weight > 0.0 {
            // the position is now ready to accrue points
            // again, let's reset every counter
            self.minimum_weight = self.weight;
            self.last_accrued_at = timestamp;
        } else if self.weight < self.minimum_weight {
            self.minimum_weight = self.weight;
        }

        Ok(())
    }
}

pub type BasePositions = Positions<(), BasePosition>;

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct TokenizedVaultPosition {
    pub base: BasePosition,
    pub shares: U256,
    pub vault_id: Bytes,
}

impl<D> Position<D> for TokenizedVaultPosition {
    fn weight(&self, _: &D) -> f64 {
        self.base.weight
    }

    fn minimum_weight(&self, _: &D) -> f64 {
        self.base.minimum_weight
    }

    fn owner(&self) -> Address {
        self.base.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.base.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.base.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.base.weight = 0.0;
        self.base.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.base.minimum_weight = self.base.weight;
    }
}

#[derive(Debug)]
pub struct TokenizedVault<D, U: TokenizedVaultUnderlyingPosition<D>> {
    _marker: PhantomData<D>,
    pub underlying_positions: HashMap<Bytes, U>,
    pub positions: HashMap<Address, TokenizedVaultPosition>,
}

impl<D, U: TokenizedVaultUnderlyingPosition<D>> Default for TokenizedVault<D, U> {
    fn default() -> Self {
        Self {
            _marker: PhantomData,
            underlying_positions: HashMap::new(),
            positions: HashMap::new(),
        }
    }
}

impl<D, U: TokenizedVaultUnderlyingPosition<D>> TokenizedVault<D, U> {
    pub fn insert_underlying_position(&mut self, position: U) {
        self.underlying_positions
            .insert(position.id().clone(), position);
    }

    pub fn insert_vault_position(
        &mut self,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        weight: Option<f64>,
        minimum_weight: Option<f64>,
        shares: U256,
        vault_id: Bytes,
    ) {
        let owner_bytes: Bytes = owner.into();

        self.positions.insert(
            owner,
            TokenizedVaultPosition {
                base: BasePosition {
                    id: Bytes::from([vault_id.clone(), owner_bytes].concat()),
                    owner,
                    last_accrued_at,
                    weight: weight.unwrap_or(0.0),
                    minimum_weight: minimum_weight.unwrap_or(0.0),
                    tokenized_vault_id: None,
                },
                shares,
                vault_id,
            },
        );
    }

    pub fn underlying_position_by_id(&mut self, id: &Bytes) -> Option<&mut U> {
        self.underlying_positions.get_mut(id)
    }

    pub fn vault_position_by_owner(
        &mut self,
        owner: &Address,
    ) -> Option<&mut TokenizedVaultPosition> {
        self.positions.get_mut(owner)
    }
}

#[derive(Debug)]
pub struct Positions<D, U: TokenizedVaultUnderlyingPosition<D>> {
    pub standalone: HashMap<Bytes, U>,
    pub tokenized_vaults: HashMap<Bytes, TokenizedVault<D, U>>,
}

impl<D, U: TokenizedVaultUnderlyingPosition<D>> Default for Positions<D, U> {
    fn default() -> Self {
        Self {
            standalone: HashMap::new(),
            tokenized_vaults: HashMap::new(),
        }
    }
}

impl<D, U: TokenizedVaultUnderlyingPosition<D>> Positions<D, U> {
    pub fn insert_base_position(&mut self, position: U) {
        if let Some(tokenized_vault_id) = position.vault_id() {
            self.tokenized_vaults
                .entry(tokenized_vault_id.clone())
                .or_default()
                .insert_underlying_position(position);
        } else {
            self.standalone.insert(position.id().clone(), position);
        }
    }

    pub fn insert_tokenized_vault_position(
        &mut self,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        weight: Option<f64>,
        minimum_weight: Option<f64>,
        shares: U256,
        vault_id: Bytes,
    ) -> anyhow::Result<()> {
        if let Some(tokenized_vault) = self.tokenized_vaults.get_mut(&vault_id) {
            tokenized_vault.insert_vault_position(
                owner,
                last_accrued_at,
                weight,
                minimum_weight,
                shares,
                vault_id,
            );
        } else {
            anyhow::bail!(
                "Tried to add a tokenized vault position for a non-registered tokenized vault with id {}",
                vault_id
            )
        }

        Ok(())
    }

    pub fn tokenized_vault_ids(&self) -> Vec<Bytes> {
        self.tokenized_vaults.keys().cloned().collect()
    }

    pub fn base_position_by_id(&mut self, id: &Bytes) -> Option<&mut U> {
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

    pub fn tokenized_vault_by_id(&mut self, id: &Bytes) -> Option<&mut TokenizedVault<D, U>> {
        self.tokenized_vaults.get_mut(id)
    }

    pub fn finalize(self) -> (Vec<U>, Vec<TokenizedVaultPosition>) {
        let mut base_positions: Vec<U> = self.standalone.into_values().collect();
        let mut tokenized_vault_positions = vec![];

        for tokenized_vault in self.tokenized_vaults.into_values() {
            base_positions.extend(tokenized_vault.underlying_positions.into_values());
            tokenized_vault_positions.extend(tokenized_vault.positions.into_values());
        }

        (base_positions, tokenized_vault_positions)
    }
}

impl<D, U: TokenizedVaultUnderlyingPosition<D>> Positions<D, U> {
    pub fn update_weights(
        &mut self,
        delta: Option<U::Delta>,
        timestamp: NaiveDateTime,
        data: &D,
    ) -> anyhow::Result<()> {
        // update standalone positions
        for position in self.standalone.values_mut() {
            position.update_weight(delta, timestamp, data)?;
        }

        // update underlying alm positions
        for tokenized_vault in self.tokenized_vaults.values_mut() {
            for position in tokenized_vault.underlying_positions.values_mut() {
                position.update_weight(delta, timestamp, data)?;
            }
        }

        self.update_tokenized_vault_weights(timestamp, data)?;

        Ok(())
    }

    pub fn update_tokenized_vault_weights(
        &mut self,
        timestamp: NaiveDateTime,
        data: &D,
    ) -> anyhow::Result<()> {
        for tokenized_vault in self.tokenized_vaults.values_mut() {
            let total_tokenized_vault_shares = tokenized_vault
                .positions
                .iter()
                .fold(U256::ZERO, |acc, (_, position)| acc + position.shares);

            for tokenized_vault_position in tokenized_vault.positions.values_mut() {
                let liquidity_share: f64 = (tokenized_vault_position.shares * U256_1_000_000
                    / total_tokenized_vault_shares)
                    .into();
                let liquidity_share = liquidity_share / 1_000_000.0;

                let previous_weight = tokenized_vault_position.base.weight;

                tokenized_vault_position.base.weight = tokenized_vault
                    .underlying_positions
                    .values()
                    .fold(0.0, |acc, position| {
                        acc + position.weight(data) * liquidity_share
                    });

                if previous_weight == 0.0 && tokenized_vault_position.base.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    tokenized_vault_position.base.minimum_weight =
                        tokenized_vault_position.base.weight;
                    tokenized_vault_position.base.last_accrued_at = timestamp;
                } else if tokenized_vault_position.base.weight
                    < tokenized_vault_position.base.minimum_weight
                {
                    tokenized_vault_position.base.minimum_weight =
                        tokenized_vault_position.base.weight;
                }
            }
        }

        Ok(())
    }

    pub fn resolved_active(
        &mut self,
        timestamp: NaiveDateTime,
        data: &D,
    ) -> anyhow::Result<Vec<&mut dyn Position<D>>> {
        self.update_weights(None, timestamp, data)?;

        let mut resolved_positions: Vec<&mut dyn Position<D>> = self
            .standalone
            .values_mut()
            .filter(|pos| pos.is_active(data))
            .map(|pos| pos as &mut dyn Position<D>)
            .collect();

        for tokenized_vault in self.tokenized_vaults.values_mut() {
            if !tokenized_vault
                .underlying_positions
                .values()
                .any(|pos| pos.is_active(data))
            {
                continue;
            }

            for tokenized_vault_position in tokenized_vault.positions.values_mut() {
                resolved_positions.push(&mut tokenized_vault_position.base as &mut dyn Position<D>);
            }
        }

        Ok(resolved_positions)
    }
}
