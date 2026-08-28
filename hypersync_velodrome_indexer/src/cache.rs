use std::collections::{HashMap, HashSet};

use alloy::primitives::B256;
use metrom_commons::types::address::Address;

use crate::entities::{
    alm_strategy::AlmStrategy, alm_strategy_position::AlmStrategyPosition, pool::Pool,
    position::Position, tick::Tick,
};

pub struct Cache {
    block_number: u64,
    hits: usize,
    entities_stored: usize,
    all_pool_addresses: HashSet<Address>,
    alm_wrapper_addresses: HashSet<Address>,
    pools: HashMap<Address, Pool>,
    positions: HashMap<(Address, B256), Position>,
    ticks: HashMap<(Address, i32), Tick>,
    alm_strategies: HashMap<Address, AlmStrategy>,
    alm_strategy_positions: HashMap<(Address, Address), AlmStrategyPosition>,
}

impl Cache {
    pub fn new(
        all_pool_addresses: HashSet<Address>,
        alm_wrapper_addresses: HashSet<Address>,
    ) -> Self {
        Cache {
            block_number: 0,
            hits: 0,
            entities_stored: 0,
            pools: HashMap::new(),
            all_pool_addresses,
            alm_wrapper_addresses,
            positions: HashMap::new(),
            ticks: HashMap::new(),
            alm_strategies: HashMap::new(),
            alm_strategy_positions: HashMap::new(),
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

        for strategy in self.alm_strategies.values_mut() {
            strategy.reset_updated();
        }

        for position in self.alm_strategy_positions.values_mut() {
            position.reset_updated();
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

    pub fn contains_position(&self, key: (Address, B256)) -> bool {
        self.positions.contains_key(&key)
    }

    pub fn insert_position(&mut self, position: Position) {
        self.positions.insert(position.cache_key(), position);
        self.entities_stored += 1;
    }

    pub fn get_position_mut(&mut self, key: (Address, B256)) -> Option<&mut Position> {
        let position = self.positions.get_mut(&key);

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

    // alm wrapper addresses

    pub fn is_alm_wrapper(&self, address: Address) -> bool {
        self.alm_wrapper_addresses.contains(&address)
    }

    pub fn add_alm_wrapper(&mut self, address: Address) {
        self.alm_wrapper_addresses.insert(address);
    }

    // alm strategies

    pub fn contains_alm_strategy(&self, wrapper: Address) -> bool {
        self.alm_strategies.contains_key(&wrapper)
    }

    pub fn insert_alm_strategy(&mut self, strategy: AlmStrategy) {
        self.alm_strategies
            .insert(strategy.wrapper_address(), strategy);
        self.entities_stored += 1;
    }

    pub fn get_alm_strategy_mut(&mut self, wrapper: Address) -> Option<&mut AlmStrategy> {
        let strategy = self.alm_strategies.get_mut(&wrapper);

        if strategy.is_some() {
            self.hits += 1;
        }

        strategy
    }

    pub fn updated_alm_strategies(&self) -> Vec<&AlmStrategy> {
        self.alm_strategies.values().filter(|s| s.updated()).collect()
    }

    // alm strategy positions

    pub fn contains_alm_strategy_position(&self, wrapper: Address, owner: Address) -> bool {
        self.alm_strategy_positions.contains_key(&(wrapper, owner))
    }

    pub fn insert_alm_strategy_position(&mut self, position: AlmStrategyPosition) {
        self.alm_strategy_positions
            .insert((position.wrapper_address(), position.owner()), position);
        self.entities_stored += 1;
    }

    pub fn get_alm_strategy_position_mut(
        &mut self,
        wrapper: Address,
        owner: Address,
    ) -> Option<&mut AlmStrategyPosition> {
        let position = self.alm_strategy_positions.get_mut(&(wrapper, owner));

        if position.is_some() {
            self.hits += 1;
        }

        position
    }

    pub fn updated_alm_strategy_positions(&self) -> Vec<&AlmStrategyPosition> {
        self.alm_strategy_positions
            .values()
            .filter(|p| p.updated())
            .collect()
    }
}
