use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::address::Address;

pub struct Pool {
    id: Address,
    token_0_tvl: U256,
    token_1_tvl: U256,
    tick: i64,
    sqrt_price_x64: U256,
    liquidity: U256,
    updated: bool,
}

impl Pool {
    pub fn new(
        id: Address,
        token_0_tvl: U256,
        token_1_tvl: U256,
        tick: i64,
        sqrt_price_x64: U256,
        liquidity: U256,
        created: bool,
    ) -> Self {
        Self {
            id,
            token_0_tvl,
            token_1_tvl,
            tick,
            sqrt_price_x64,
            liquidity,
            updated: created,
        }
    }

    pub fn id(&self) -> Address {
        self.id
    }

    pub fn token_0_tvl(&self) -> U256 {
        self.token_0_tvl
    }

    pub fn token_1_tvl(&self) -> U256 {
        self.token_1_tvl
    }

    pub fn tick(&self) -> i64 {
        self.tick
    }

    pub fn sqrt_price_x64(&self) -> U256 {
        self.sqrt_price_x64
    }

    pub fn liquidity(&self) -> U256 {
        self.liquidity
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }

    pub fn update_token_0_tvl(&mut self, token_0_tvl: U256) {
        if self.token_0_tvl != token_0_tvl {
            self.updated = true;
            self.token_0_tvl = token_0_tvl;
        }
    }

    pub fn update_token_1_tvl(&mut self, token_1_tvl: U256) {
        if self.token_1_tvl != token_1_tvl {
            self.updated = true;
            self.token_1_tvl = token_1_tvl;
        }
    }

    pub fn update_tick(&mut self, tick: i64) {
        if self.tick != tick {
            self.updated = true;
            self.tick = tick;
        }
    }

    pub fn update_sqrt_price_x64(&mut self, sqrt_price_x64: U256) {
        if self.sqrt_price_x64 != sqrt_price_x64 {
            self.updated = true;
            self.sqrt_price_x64 = sqrt_price_x64;
        }
    }

    pub fn increase_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }
}
