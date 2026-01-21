use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::address::Address;

#[derive(Debug)]
pub struct Position {
    id: Address,
    pool_id: Address,
    lower_tick: i32,
    upper_tick: i32,
    owner: Address,
    liquidity: U256,
    deleted: bool,
    updated: bool,
}

impl Position {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: Address,
        pool_id: Address,
        lower_tick: i32,
        upper_tick: i32,
        owner: Address,
        liquidity: U256,
        deleted: bool,
        created: bool,
    ) -> Self {
        Self {
            id,
            pool_id,
            lower_tick,
            upper_tick,
            owner,
            liquidity,
            deleted,
            updated: created,
        }
    }

    pub fn id(&self) -> Address {
        self.id
    }

    pub fn pool_id(&self) -> Address {
        self.pool_id
    }

    pub fn lower_tick(&self) -> i32 {
        self.lower_tick
    }

    pub fn upper_tick(&self) -> i32 {
        self.upper_tick
    }

    pub fn owner(&self) -> Address {
        self.owner
    }

    pub fn liquidity(&self) -> U256 {
        self.liquidity
    }

    pub fn deleted(&self) -> bool {
        self.deleted
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }

    pub fn increase_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_add(delta).with_context(|| {
                format!(
                    "Overflow increasing liquidity on position with id {}",
                    self.id()
                )
            })?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_sub(delta).with_context(|| {
                format!(
                    "Underflow decreasing liquidity on position with id {}",
                    self.id()
                )
            })?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn update_owner(&mut self, owner: Address) {
        if self.owner != owner {
            self.updated = true;
            self.owner = owner;
        }
    }

    pub fn update_deleted(&mut self, deleted: bool) {
        if self.deleted != deleted {
            self.updated = true;
            self.deleted = deleted;
        }
    }
}
