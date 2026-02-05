use metrom_commons::types::address::Address;

#[derive(Debug)]
pub struct Vault {
    id: Address,
    pool: Address,
    position_id: Address,
    updated: bool,
}

impl Vault {
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: Address, pool: Address, position_id: Address, created: bool) -> Self {
        Self {
            id,
            pool,
            position_id,
            updated: created,
        }
    }

    pub fn id(&self) -> Address {
        self.id
    }

    pub fn pool(&self) -> Address {
        self.pool
    }

    pub fn position_id(&self) -> Address {
        self.position_id
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn reset_updated(&mut self) {
        self.updated = false;
    }

    pub fn set_position_id(&mut self, position_id: Address) {
        if position_id != self.position_id {
            self.position_id = position_id;
            self.updated = true;
        }
    }
}
