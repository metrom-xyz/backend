use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::address::Address;

#[derive(Debug)]
pub struct Position {
    vault_id: Address,
    pool_id: Address,
    owner: Address,
    shares: U256,
    updated: bool,
}

impl Position {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        vault_id: Address,
        pool_id: Address,
        owner: Address,
        shares: U256,
        created: bool,
    ) -> Self {
        Self {
            vault_id,
            pool_id,
            owner,
            shares,
            updated: created,
        }
    }

    pub fn vault_id(&self) -> Address {
        self.vault_id
    }

    pub fn pool_id(&self) -> Address {
        self.pool_id
    }

    pub fn owner(&self) -> Address {
        self.owner
    }

    pub fn shares(&self) -> U256 {
        self.shares
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }

    pub fn increase_shares(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.shares = self.shares.checked_add(delta).with_context(|| {
                format!(
                    "Overflow increasing shares on position owned by {} on vault with id {}",
                    self.owner, self.vault_id
                )
            })?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_shares(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.shares = self.shares.checked_sub(delta).with_context(|| {
                format!(
                    "Underflow decreasing shares on position owned by {} on vault with id {}",
                    self.owner, self.vault_id
                )
            })?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn set_shares(&mut self, shares: U256) {
        if shares != self.shares {
            self.shares = shares;
            self.updated = true;
        }
    }
}
