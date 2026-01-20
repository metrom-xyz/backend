use alloy::primitives::I256;
use metrom_commons::types::address::Address;

pub struct Tick {
    id: i32,
    pool: Address,
    liquidity_gross: I256,
    liquidity_net: I256,
    updated: bool,
}

impl Tick {
    pub fn new(
        id: i32,
        pool: Address,
        liquidity_gross: I256,
        liquidity_net: I256,
        created: bool,
    ) -> Self {
        Self {
            id,
            pool,
            liquidity_gross,
            liquidity_net,
            updated: created,
        }
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    pub fn pool(&self) -> Address {
        self.pool
    }

    pub fn liquidity_gross(&self) -> I256 {
        self.liquidity_gross
    }

    pub fn liquidity_net(&self) -> I256 {
        self.liquidity_gross
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn apply_liquidity_gross_delta(&mut self, delta: I256) {
        if !delta.is_zero() {
            self.liquidity_gross += delta;
            self.updated = true;
        }
    }

    pub fn apply_liquidity_net_delta(&mut self, delta: I256) {
        if !delta.is_zero() {
            self.liquidity_net += delta;
            self.updated = true;
        }
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }
}
