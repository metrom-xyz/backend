use alloy::primitives::U256;
use metrom_commons::types::address::Address;

pub struct Pool {
    id: Address,
    token_a_tvl: U256,
    token_b_tvl: U256,
    tick: i32,
    sqrt_price_x64: U256,
    liquidity: U256,
    updated: bool,
}

impl Pool {
    pub fn new(
        id: Address,
        token_a_tvl: U256,
        token_b_tvl: U256,
        tick: i32,
        sqrt_price_x64: U256,
        liquidity: U256,
        created: bool,
    ) -> Self {
        Self {
            id,
            token_a_tvl,
            token_b_tvl,
            tick,
            sqrt_price_x64,
            liquidity,
            updated: created,
        }
    }

    pub fn id(&self) -> Address {
        self.id
    }

    pub fn token_a_tvl(&self) -> U256 {
        self.token_a_tvl
    }

    pub fn token_b_tvl(&self) -> U256 {
        self.token_b_tvl
    }

    pub fn tick(&self) -> i32 {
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

    pub fn update_token_a_tvl(&mut self, token_a_tvl: U256) {
        if self.token_a_tvl != token_a_tvl {
            self.updated = true;
            self.token_a_tvl = token_a_tvl;
        }
    }

    pub fn update_token_b_tvl(&mut self, token_b_tvl: U256) {
        if self.token_b_tvl != token_b_tvl {
            self.updated = true;
            self.token_b_tvl = token_b_tvl;
        }
    }

    pub fn update_tick(&mut self, tick: i32) {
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

    pub fn update_liquidity(&mut self, liquidity: U256) {
        if self.liquidity != liquidity {
            self.updated = true;
            self.liquidity = liquidity;
        }
    }
}
