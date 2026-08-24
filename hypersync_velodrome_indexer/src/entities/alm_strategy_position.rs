use alloy::primitives::I256;
use metrom_commons::types::address::Address;

pub struct AlmStrategyPosition {
    wrapper_address: Address,
    owner: Address,
    pool: Address,
    liquidity: I256,
    updated: bool,
}

impl AlmStrategyPosition {
    pub fn new(
        wrapper_address: Address,
        owner: Address,
        pool: Address,
        liquidity: I256,
        created: bool,
    ) -> Self {
        Self {
            wrapper_address,
            owner,
            pool,
            liquidity,
            updated: created,
        }
    }

    pub fn wrapper_address(&self) -> Address {
        self.wrapper_address
    }

    pub fn owner(&self) -> Address {
        self.owner
    }

    pub fn pool(&self) -> Address {
        self.pool
    }

    pub fn liquidity(&self) -> I256 {
        self.liquidity
    }

    pub fn updated(&self) -> bool {
        self.updated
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
