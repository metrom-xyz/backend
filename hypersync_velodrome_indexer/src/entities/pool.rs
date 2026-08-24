use alloy::primitives::{I256, U256};
use metrom_commons::types::address::Address;

pub struct Pool {
    address: Address,
    fee: i32,
    token_0_tvl: I256,
    token_1_tvl: I256,
    tick: i32,
    sqrt_price_x96: U256,
    liquidity: I256,
    updated: bool,
}

impl Pool {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        address: Address,
        fee: i32,
        token_0_tvl: I256,
        token_1_tvl: I256,
        tick: i32,
        sqrt_price_x96: U256,
        liquidity: I256,
        created: bool,
    ) -> Self {
        Self {
            address,
            fee,
            token_0_tvl,
            token_1_tvl,
            tick,
            sqrt_price_x96,
            liquidity,
            updated: created,
        }
    }

    pub fn address(&self) -> Address {
        self.address
    }

    pub fn fee(&self) -> i32 {
        self.fee
    }

    pub fn token_0_tvl(&self) -> I256 {
        self.token_0_tvl
    }

    pub fn token_1_tvl(&self) -> I256 {
        self.token_1_tvl
    }

    pub fn tick(&self) -> i32 {
        self.tick
    }

    pub fn sqrt_price_x96(&self) -> U256 {
        self.sqrt_price_x96
    }

    pub fn liquidity(&self) -> I256 {
        self.liquidity
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn apply_token_0_tvl_delta(&mut self, delta: I256) {
        if !delta.is_zero() {
            self.token_0_tvl += delta;
            self.updated = true;
        }
    }

    pub fn apply_token_1_tvl_delta(&mut self, delta: I256) {
        if !delta.is_zero() {
            self.token_1_tvl += delta;
            self.updated = true;
        }
    }

    pub fn update_tick(&mut self, tick: i32) {
        if self.tick != tick {
            self.updated = true;
            self.tick = tick;
        }
    }

    pub fn update_sqrt_price_x96(&mut self, sqrt_price_x96: U256) {
        if self.sqrt_price_x96 != sqrt_price_x96 {
            self.updated = true;
            self.sqrt_price_x96 = sqrt_price_x96;
        }
    }

    pub fn update_liquidity(&mut self, liquidity: I256) {
        if self.liquidity != liquidity {
            self.updated = true;
            self.liquidity = liquidity;
        }
    }

    pub fn apply_liquidity_delta(&mut self, delta: I256) {
        if !delta.is_zero() {
            self.liquidity += delta;
            self.updated = true;
        }
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }
}
