use std::collections::{HashMap, HashSet};

use alloy::primitives::B256;
use metrom_commons::types::address::Address;

use crate::entities::{pool::Pool, position::Position, tick::Tick};

pub struct Cache {
    block_number: u64,
    hits: usize,
    entities_stored: usize,
    all_pool_addresses: HashSet<Address>,
    pools: HashMap<Address, Pool>,
    positions: HashMap<B256, Position>,
    ticks: HashMap<(Address, i32), Tick>,
}

impl Cache {
    pub fn new(all_pool_addresses: HashSet<Address>) -> Self {
        Cache {
            block_number: 0,
            hits: 0,
            entities_stored: 0,
            pools: HashMap::new(),
            all_pool_addresses,
            positions: HashMap::new(),
            ticks: HashMap::new(),
        }
    }

    pub fn block_number(&self) -> u64 {
        self.block_number
    }

    pub fn hits(&self) -> usize {
        self.hits
    }

    pub fn entities_stored(&self) -> usize {
        self.entities_stored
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

    pub fn reset_hits(&mut self) {
        self.hits = 0;
    }

    // pools

    pub fn contains_pool(&self, id: Address) -> bool {
        self.pools.contains_key(&id)
    }

    pub fn insert_pool(&mut self, pool: Pool) {
        self.pools.insert(pool.address(), pool);
        self.entities_stored += 1;
    }

    pub fn get_pool_mut(&mut self, address: Address) -> Option<&mut Pool> {
        let pool = self.pools.get_mut(&address);

        if pool.is_some() {
            self.hits += 1;
        }

        pool
    }

    pub fn updated_pools(&self) -> Vec<&Pool> {
        self.pools.values().filter(|p| p.updated()).collect()
    }

    // pool addresses

    pub fn add_pool_address(&mut self, address: Address) {
        self.all_pool_addresses.insert(address);
    }

    pub fn all_pool_addresses(&self) -> Vec<Address> {
        self.all_pool_addresses.iter().copied().collect()
    }

    // positions

    pub fn contains_position(&self, id: B256) -> bool {
        self.positions.contains_key(&id)
    }

    pub fn insert_position(&mut self, position: Position) {
        self.positions.insert(position.id(), position);
        self.entities_stored += 1;
    }

    pub fn get_position_mut(&mut self, id: B256) -> Option<&mut Position> {
        let position = self.positions.get_mut(&id);

        if position.is_some() {
            self.hits += 1;
        }

        position
    }

    pub fn updated_positions(&self) -> Vec<&Position> {
        self.positions.values().filter(|p| p.updated()).collect()
    }

    // ticks

    pub fn contains_tick(&self, pool_id: Address, id: i32) -> bool {
        self.ticks.contains_key(&(pool_id, id))
    }

    pub fn insert_tick(&mut self, tick: Tick) {
        self.ticks.insert((tick.pool(), tick.id()), tick);
        self.entities_stored += 1;
    }

    pub fn get_tick_mut(&mut self, pool_id: Address, id: i32) -> Option<&mut Tick> {
        let tick = self.ticks.get_mut(&(pool_id, id));

        if tick.is_some() {
            self.hits += 1;
        }

        tick
    }

    pub fn updated_ticks(&self) -> Vec<&Tick> {
        self.ticks.values().filter(|p| p.updated()).collect()
    }
}
