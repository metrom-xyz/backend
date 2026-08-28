use alloy::primitives::{B256, I256};
use metrom_commons::types::address::Address;

use crate::utils::token_id_to_bytes;

pub struct Position {
    id: B256,
    pool: Address,
    nft_position_manager: Option<Address>,
    owner: Address,
    liquidity: I256,
    tokenized_vault_id: Option<Address>,
    updated: bool,
}

impl Position {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: B256,
        pool: Address,
        nft_position_manager: Option<Address>,
        owner: Address,
        liquidity: I256,
        tokenized_vault_id: Option<Address>,
        created: bool,
    ) -> Self {
        Self {
            id,
            pool,
            nft_position_manager,
            owner,
            liquidity,
            tokenized_vault_id,
            updated: created,
        }
    }

    pub fn cache_key(&self) -> (Address, B256) {
        (self.nft_position_manager.unwrap_or(self.pool), self.id)
    }

    pub fn db_id(&self) -> &[u8] {
        if self.nft_position_manager.is_none() {
            &self.id.0
        } else {
            token_id_to_bytes(&self.id)
        }
    }

    pub fn pool(&self) -> Address {
        self.pool
    }

    pub fn owner(&self) -> Address {
        self.owner
    }

    pub fn liquidity(&self) -> I256 {
        self.liquidity
    }

    pub fn tokenized_vault_id(&self) -> Option<Address> {
        self.tokenized_vault_id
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

    pub fn update_owner(&mut self, owner: Address) {
        if self.owner != owner {
            self.updated = true;
            self.owner = owner;
        }
    }

    pub fn set_tokenized_vault_id(&mut self, tokenized_vault_id: Option<Address>) {
        if self.tokenized_vault_id != tokenized_vault_id {
            self.updated = true;
            self.tokenized_vault_id = tokenized_vault_id;
        }
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }
}
