use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;

pub struct Tick {
    id: i32,
    pool_id: Address,
    liquidity_gross: U256,
    liquidity_net: I256,
    updated: bool,
}

impl Tick {
    pub fn new(
        id: i32,
        pool_id: Address,
        liquidity_gross: U256,
        liquidity_net: I256,
        created: bool,
    ) -> Self {
        Self {
            id,
            pool_id,
            liquidity_gross,
            liquidity_net,
            updated: created,
        }
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn pool_id(&self) -> Address {
        self.pool_id
    }

    pub fn liquidity_gross(&self) -> U256 {
        self.liquidity_gross
    }

    pub fn liquidity_net(&self) -> I256 {
        self.liquidity_net
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn reset_updated(&mut self) {
        self.updated = false
    }

    pub fn increase_liquidity_gross(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_gross = self
                .liquidity_gross
                .checked_add(delta)
                .context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity_gross(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_gross = self
                .liquidity_gross
                .checked_sub(delta)
                .context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn increase_liquidity_net(&mut self, delta: I256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_net = self.liquidity_net.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity_net(&mut self, delta: I256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_net = self.liquidity_net.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }
}
