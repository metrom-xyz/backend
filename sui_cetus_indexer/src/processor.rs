use std::sync::Arc;

use alloy::primitives::{I256, U256};
use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    serde::{SerdeI256, SerdeU256},
};
use metrom_sui_indexer_sdk::utils::{event_id, iter_package_events};
use sui_indexer_alt_framework::{
    pipeline::{Processor, sequential::Handler},
    postgres::{Connection, Db},
    types::full_checkpoint_content::Checkpoint,
};

use crate::{
    db,
    move_events::{
        self, ADD_LIQUIDITY_EVENT, ADD_LIQUIDITY_PREFIX, ADD_LIQUIDITY_V2_EVENT,
        OPEN_POSITION_EVENT, POOL_MODULE, REMOVE_LIQUIDITY_EVENT, REMOVE_LIQUIDITY_PREFIX,
        REMOVE_LIQUIDITY_V2_EVENT, SWAP_EVENT,
    },
    supervisor::Shared,
};

pub struct Meta {
    pub checkpoint: i64,
    pub event_seq: i64,
    pub timestamp: NaiveDateTime,
}

pub enum CetusRow {
    OpenPosition {
        meta: Meta,
        sender: Address,
        event: move_events::OpenPositionEvent,
    },
    Liquidity {
        meta: Meta,
        removed: bool,
        event: move_events::LiquidityEvent,
    },
    Swap {
        meta: Meta,
        event: move_events::SwapEvent,
    },
}

pub struct CetusHandler {
    pub chain_id: i32,
    pub cetus_package_id: Address,
    pub cetus_upgrade_package_ids: Vec<Address>,
    pub shared: Arc<Shared>,
}

#[async_trait::async_trait]
impl Processor for CetusHandler {
    const NAME: &'static str = "sui_cetus";

    type Value = CetusRow;

    async fn process(&self, checkpoint: &Arc<Checkpoint>) -> Result<Vec<Self::Value>> {
        let mut events = iter_package_events(checkpoint, &self.cetus_package_id)?;
        for upgrade_package_id in &self.cetus_upgrade_package_ids {
            events.extend(iter_package_events(checkpoint, upgrade_package_id)?);
        }

        let mut rows = Vec::new();
        for event in events
            .into_iter()
            .filter(|event| event.module == POOL_MODULE)
        {
            let meta = Meta {
                checkpoint: event.checkpoint_sequence_number,
                event_seq: event.event_seq,
                timestamp: event.timestamp,
            };
            let row = match event.name.as_str() {
                OPEN_POSITION_EVENT => {
                    let sender = Address::from(
                        <[u8; 32]>::try_from(event.sender.as_slice())
                            .context("Cetus event sender is not 32 bytes")?,
                    );
                    CetusRow::OpenPosition {
                        meta,
                        sender,
                        event: event.decode()?,
                    }
                }
                ADD_LIQUIDITY_EVENT => CetusRow::Liquidity {
                    meta,
                    removed: false,
                    event: event.decode()?,
                },
                REMOVE_LIQUIDITY_EVENT => CetusRow::Liquidity {
                    meta,
                    removed: true,
                    event: event.decode()?,
                },
                ADD_LIQUIDITY_V2_EVENT => CetusRow::Liquidity {
                    meta,
                    removed: false,
                    event: event.decode::<move_events::LiquidityEventV2>()?.into(),
                },
                REMOVE_LIQUIDITY_V2_EVENT => CetusRow::Liquidity {
                    meta,
                    removed: true,
                    event: event.decode::<move_events::LiquidityEventV2>()?.into(),
                },
                SWAP_EVENT => CetusRow::Swap {
                    meta,
                    event: event.decode()?,
                },
                name if name.starts_with(ADD_LIQUIDITY_PREFIX)
                    || name.starts_with(REMOVE_LIQUIDITY_PREFIX) =>
                {
                    anyhow::bail!(
                        "Unhandled Cetus liquidity event {name} in module {} at checkpoint {} seq {}; \
                         likely a new CLMM package upgrade with a changed layout — add its handling \
                         before it silently drops reward-bearing liquidity",
                        event.module,
                        event.checkpoint_sequence_number,
                        event.event_seq
                    );
                }
                _ => continue,
            };
            rows.push(row);
        }
        Ok(rows)
    }
}

#[async_trait::async_trait]
impl Handler for CetusHandler {
    type Store = Db;
    type Batch = Vec<CetusRow>;

    fn batch(&self, batch: &mut Self::Batch, values: std::vec::IntoIter<Self::Value>) {
        batch.extend(values);
    }

    async fn commit<'a>(&self, batch: &Self::Batch, conn: &mut Connection<'a>) -> Result<usize> {
        let active = self.shared.active.read().await;
        let floors = self.shared.floors.read().await;
        let keep = |pool: &Address, checkpoint: i64| {
            active.contains(pool) && floors.get(pool).is_some_and(|floor| checkpoint > *floor)
        };

        let mut affected = 0;
        for row in batch {
            match row {
                CetusRow::OpenPosition {
                    meta,
                    sender,
                    event,
                } => {
                    if !keep(&event.pool.0, meta.checkpoint) {
                        continue;
                    }
                    db::insert_position_from_event(
                        conn,
                        self.chain_id,
                        event.pool.0,
                        event.position.0,
                        event.tick_lower.value(),
                        event.tick_upper.value(),
                        *sender,
                    )
                    .await?;
                    affected += 1;
                }
                CetusRow::Liquidity {
                    meta,
                    removed,
                    event,
                } => {
                    if !keep(&event.pool.0, meta.checkpoint) {
                        continue;
                    }
                    let magnitude = I256::try_from(U256::from(event.liquidity))
                        .with_context(|| format!("Liquidity {} overflows I256", event.liquidity))?;
                    db::insert_liquidity_event(
                        conn,
                        self.chain_id,
                        event.pool.0,
                        event.position.0,
                        event_id(meta.checkpoint, meta.event_seq),
                        meta.timestamp,
                        event.tick_lower.value(),
                        event.tick_upper.value(),
                        SerdeI256(if *removed { -magnitude } else { magnitude }),
                        SerdeU256(U256::from(event.after_liquidity)),
                    )
                    .await?;
                    affected += 1;
                }
                CetusRow::Swap { meta, event } => {
                    if !keep(&event.pool.0, meta.checkpoint) {
                        continue;
                    }
                    db::insert_swap_event(
                        conn,
                        self.chain_id,
                        event.pool.0,
                        event_id(meta.checkpoint, meta.event_seq),
                        meta.timestamp,
                        SerdeU256(U256::from(event.after_sqrt_price)),
                    )
                    .await?;
                    affected += 1;
                }
            }
        }
        Ok(affected)
    }
}
