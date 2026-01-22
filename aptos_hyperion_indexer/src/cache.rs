use std::collections::{HashMap, HashSet};

use chrono::{NaiveDateTime, TimeDelta, Utc};
use metrom_commons::types::address::Address;

use crate::entities::{pool::Pool, position::Position, tick::Tick};

const LAST_ACCESSED_EVICTION_DURATION: TimeDelta = TimeDelta::minutes(5);

pub struct CachedEntity<E> {
    pub last_accessed: NaiveDateTime,
    pub entity: E,
}

impl<E> CachedEntity<E> {
    pub fn update_last_accessed(&mut self) {
        self.last_accessed = Utc::now().naive_utc();
    }
}

impl<E> From<E> for CachedEntity<E> {
    fn from(value: E) -> Self {
        Self {
            last_accessed: Utc::now().naive_utc(),
            entity: value,
        }
    }
}

pub struct Cache {
    block_number: u64,
    hits: usize,
    pools: HashMap<Address, CachedEntity<Pool>>,
    all_position_ids: HashSet<Address>,
    positions: HashMap<Address, CachedEntity<Position>>,
    ticks: HashMap<(Address, i32), CachedEntity<Tick>>,
}

impl Cache {
    pub fn new(all_position_ids: HashSet<Address>) -> Self {
        Cache {
            block_number: 0,
            hits: 0,
            pools: HashMap::new(),
            all_position_ids,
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
        self.pools.len() + self.positions.len() + self.ticks.len()
    }

    pub fn on_block_change(&mut self, block_number: u64) {
        self.reset_updated_state();
        self.block_number = block_number;
    }

    pub fn reset_updated_state(&mut self) {
        for pool in self.pools.values_mut() {
            pool.entity.reset_updated();
        }

        for position in self.positions.values_mut() {
            position.entity.reset_updated();
        }

        for tick in self.ticks.values_mut() {
            tick.entity.reset_updated();
        }
    }

    pub fn clean_and_reset_hits(&mut self) {
        let now = Utc::now().naive_utc();

        self.pools
            .retain(|_, pool| (now - pool.last_accessed) <= LAST_ACCESSED_EVICTION_DURATION);
        self.positions.retain(|_, position| {
            (now - position.last_accessed) <= LAST_ACCESSED_EVICTION_DURATION
        });
        self.ticks
            .retain(|_, tick| (now - tick.last_accessed) <= LAST_ACCESSED_EVICTION_DURATION);

        self.hits = 0;
    }

    // pools

    pub fn contains_pool(&self, id: Address) -> bool {
        self.pools.contains_key(&id)
    }

    pub fn insert_pool(&mut self, pool: Pool) {
        self.pools.insert(pool.id(), pool.into());
    }

    pub fn get_pool_mut(&mut self, id: Address) -> Option<&mut Pool> {
        self.pools.get_mut(&id).map(|pool| {
            pool.update_last_accessed();
            self.hits += 1;
            &mut pool.entity
        })
    }

    pub fn updated_pools(&self) -> Vec<&Pool> {
        self.pools
            .values()
            .filter_map(|pool| pool.entity.updated().then_some(&pool.entity))
            .collect()
    }

    // position ids

    pub fn add_position_id(&mut self, id: Address) {
        self.all_position_ids.insert(id);
    }

    pub fn is_position_id(&self, id: &Address) -> bool {
        self.all_position_ids.contains(id)
    }

    // positions

    pub fn contains_position(&self, id: Address) -> bool {
        self.positions.contains_key(&id)
    }

    pub fn insert_position(&mut self, position: Position) {
        self.positions.insert(position.id(), position.into());
    }

    pub fn get_position_mut(&mut self, id: Address) -> Option<&mut Position> {
        self.positions.get_mut(&id).map(|position| {
            position.update_last_accessed();
            self.hits += 1;
            &mut position.entity
        })
    }

    pub fn updated_positions(&self) -> Vec<&Position> {
        self.positions
            .values()
            .filter_map(|position| position.entity.updated().then_some(&position.entity))
            .collect()
    }

    // ticks

    pub fn contains_tick(&self, pool_id: Address, id: i32) -> bool {
        self.ticks.contains_key(&(pool_id, id))
    }

    pub fn insert_tick(&mut self, tick: Tick) {
        self.ticks.insert((tick.pool_id(), tick.id()), tick.into());
    }

    pub fn get_tick_mut(&mut self, pool_id: Address, id: i32) -> Option<&mut Tick> {
        self.ticks.get_mut(&(pool_id, id)).map(|tick| {
            tick.update_last_accessed();
            self.hits += 1;
            &mut tick.entity
        })
    }

    pub fn updated_ticks(&self) -> Vec<&Tick> {
        self.ticks
            .values()
            .filter_map(|tick| tick.entity.updated().then_some(&tick.entity))
            .collect()
    }
}
