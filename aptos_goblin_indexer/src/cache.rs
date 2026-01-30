use std::collections::HashMap;

use chrono::{NaiveDateTime, TimeDelta, Utc};
use metrom_commons::types::address::Address;

use crate::entities::position::Position;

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

#[derive(Default)]
pub struct Cache {
    block_number: u64,
    hits: usize,
    positions: HashMap<(Address, Address), CachedEntity<Position>>,
}

impl Cache {
    pub fn block_number(&self) -> u64 {
        self.block_number
    }

    pub fn hits(&self) -> usize {
        self.hits
    }

    pub fn entities_stored(&self) -> usize {
        self.positions.len()
    }

    pub fn on_block_change(&mut self, block_number: u64) {
        self.reset_updated_state();
        self.block_number = block_number;
    }

    pub fn reset_updated_state(&mut self) {
        for position in self.positions.values_mut() {
            position.entity.reset_updated();
        }
    }

    pub fn clean_and_reset_hits(&mut self) {
        let now = Utc::now().naive_utc();

        self.positions.retain(|_, position| {
            (now - position.last_accessed) <= LAST_ACCESSED_EVICTION_DURATION
        });

        self.hits = 0;
    }

    pub fn contains_position(&self, vault: Address, owner: Address) -> bool {
        self.positions.contains_key(&(vault, owner))
    }

    pub fn insert_position(&mut self, position: Position) {
        self.positions
            .insert((position.vault_id(), position.owner()), position.into());
    }

    pub fn get_position_mut(&mut self, vault: Address, owner: Address) -> Option<&mut Position> {
        self.positions.get_mut(&(vault, owner)).map(|position| {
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
}
