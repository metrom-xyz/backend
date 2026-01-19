use std::collections::HashMap;

use metrom_commons::types::address::Address;

use crate::batch_db::entities::{pools::Pool, position::Position, tick::Tick};

#[derive(Default)]
pub struct DbCache {
    block_number: u64,
    pools: HashMap<Address, Pool>,
    positions: HashMap<Address, Position>,
    ticks: HashMap<(Address, i32), Tick>,
}

impl DbCache {
    pub fn block_number(&self) -> u64 {
        self.block_number
    }

    pub fn on_block_change(&mut self, block_number: u64) {
        self.reset_updated_state();
        self.block_number = block_number;
    }

    pub fn reset_updated_state(&mut self) {
        for pool in self.pools.values_mut() {
            pool.reset_updated();
        }

        for position in self.positions.values_mut() {
            position.reset_updated();
        }

        for tick in self.ticks.values_mut() {
            tick.reset_updated();
        }
    }

    // pools

    pub fn contains_pool(&self, id: Address) -> bool {
        self.pools.contains_key(&id)
    }

    pub fn insert_pool(&mut self, pool: Pool) {
        self.pools.insert(pool.id(), pool);
    }

    pub fn get_pool_mut(&mut self, id: Address) -> Option<&mut Pool> {
        self.pools.get_mut(&id)
    }

    pub fn updated_pools(&self) -> Vec<&Pool> {
        self.pools.values().filter(|p| p.updated()).collect()
    }

    // positions

    pub fn contains_position(&self, id: Address) -> bool {
        self.positions.contains_key(&id)
    }

    pub fn insert_position(&mut self, position: Position) {
        self.positions.insert(position.id(), position);
    }

    pub fn get_position_mut(&mut self, id: Address) -> Option<&mut Position> {
        self.positions.get_mut(&id)
    }

    pub fn updated_positions(&self) -> Vec<&Position> {
        self.positions.values().filter(|p| p.updated()).collect()
    }

    // ticks

    pub fn contains_tick(&self, pool_id: Address, id: i32) -> bool {
        self.ticks.contains_key(&(pool_id, id))
    }

    pub fn insert_tick(&mut self, tick: Tick) {
        self.ticks.insert((tick.pool_id(), tick.id()), tick);
    }

    pub fn get_tick_mut(&mut self, pool_id: Address, id: i32) -> Option<&mut Tick> {
        self.ticks.get_mut(&(pool_id, id))
    }

    pub fn updated_ticks(&self) -> Vec<&Tick> {
        self.ticks.values().filter(|p| p.updated()).collect()
    }
}
