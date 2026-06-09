use std::collections::HashSet;

use alloy::primitives::{B256, U64, U256};
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{db, types::address::Address};
use metrom_solana_indexer_sdk::utils::native_u64_to_wrapped_u64;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .await
                .context("Could not connect to the database")?,
        })
    }

    pub async fn get_pool_checkpoint(
        &self,
        chain_id: i32,
        pool: Address,
    ) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_slot FROM indexing_checkpoints
                WHERE chain_id = $1 AND pool = $2",
                &[&chain_id, &pool],
            )
            .await?;

        Ok(match maybe_row {
            Some(row) => {
                let slot: U64 = row.try_get("last_success_slot")?;
                Some(slot.try_into().unwrap())
            }
            None => None,
        })
    }

    pub async fn update_checkpointing(
        &self,
        chain_id: i32,
        pool: Address,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_checkpoints(
                    chain_id, pool, last_success_slot, last_updated, last_success_timestamp
                ) VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, pool) DO UPDATE SET
                    last_success_slot = GREATEST(indexing_checkpoints.last_success_slot, EXCLUDED.last_success_slot),
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = GREATEST(indexing_checkpoints.last_success_timestamp, EXCLUDED.last_success_timestamp)", &[
                &chain_id,
                &pool,
                &native_u64_to_wrapped_u64(slot)?,
                &Utc::now().naive_utc(),
                &timestamp,
            ])
            .await?;
        Ok(())
    }

    pub async fn active_pools(&self, chain_id: i32) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT pool FROM indexing_checkpoints WHERE chain_id = $1 AND active = TRUE",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not load active pools for chain {chain_id}"))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row.try_get("pool")?);
        }
        Ok(out)
    }

    pub async fn register_pool(&self, chain_id: i32, pool: Address) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_checkpoints(chain_id, pool, last_updated)
                VALUES ($1, $2, $3)
                ON CONFLICT (chain_id, pool) DO UPDATE SET active = TRUE",
                &[&chain_id, &pool, &Utc::now().naive_utc()],
            )
            .await
            .with_context(|| format!("Could not register pool {pool} on chain {chain_id}"))?;
        Ok(())
    }

    pub async fn upsert_indexing_task(
        &self,
        chain_id: i32,
        pool: Address,
        campaign_id: B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_tasks(chain_id, pool, campaign_id, from_time, to_time)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, pool, campaign_id) DO UPDATE
                SET from_time = EXCLUDED.from_time,
                    to_time   = EXCLUDED.to_time",
                &[
                    &chain_id,
                    &pool,
                    &campaign_id.as_slice(),
                    &from_time,
                    &to_time,
                ],
            )
            .await
            .with_context(|| format!("Could not upsert indexing task for pool {pool}"))?;
        Ok(())
    }

    pub async fn pool_should_index(
        &self,
        chain_id: i32,
        pool: Address,
        cooldown: chrono::Duration,
        lead: chrono::Duration,
    ) -> anyhow::Result<bool> {
        let now = Utc::now().naive_utc();
        let to_cutoff = now - cooldown;
        let from_cutoff = now + lead;
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM indexing_tasks
                    WHERE chain_id = $1 AND pool = $2
                        AND to_time > $3 AND from_time <= $4
                ) AS should_index",
                &[&chain_id, &pool, &to_cutoff, &from_cutoff],
            )
            .await
            .with_context(|| format!("Could not check indexing window for pool {pool}"))?;
        Ok(row.try_get("should_index")?)
    }

    pub async fn pool_is_expired(
        &self,
        chain_id: i32,
        pool: Address,
        cooldown: chrono::Duration,
    ) -> anyhow::Result<bool> {
        let to_cutoff = Utc::now().naive_utc() - cooldown;
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT NOT EXISTS (
                    SELECT 1 FROM indexing_tasks
                    WHERE chain_id = $1 AND pool = $2 AND to_time > $3
                ) AS expired",
                &[&chain_id, &pool, &to_cutoff],
            )
            .await
            .with_context(|| format!("Could not check expiry for pool {pool}"))?;
        Ok(row.try_get("expired")?)
    }

    pub async fn mark_paused(&self, chain_id: i32, pool: Address) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE indexing_checkpoints SET active = FALSE
                WHERE chain_id = $1 AND pool = $2",
                &[&chain_id, &pool],
            )
            .await?;
        Ok(())
    }

    /// Positions with non-zero liquidity and a known mint, for owner resolution.
    pub async fn resolvable_positions(&self, chain_id: i32) -> anyhow::Result<Vec<PositionOwner>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT pool_id, id, position_mint, \"owner\" FROM positions
                WHERE chain_id = $1 AND position_mint IS NOT NULL AND liquidity > 0",
                &[&chain_id],
            )
            .await
            .context("Could not load resolvable positions")?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(PositionOwner {
                pool_id: row.try_get("pool_id")?,
                id: row.try_get("id")?,
                mint: row.try_get("position_mint")?,
                owner: row.try_get("owner")?,
            });
        }
        Ok(out)
    }

    /// Update a position's owner and record a slot-keyed version. Call only when
    /// the owner actually changed.
    pub async fn set_position_owner(
        &self,
        chain_id: i32,
        pool_id: Address,
        id: Address,
        owner: Address,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        let client = self.pool.get().await?;
        client
            .execute(
                "UPDATE positions SET \"owner\" = $4
                WHERE chain_id = $1 AND pool_id = $2 AND id = $3",
                &[&chain_id, &pool_id, &id, &owner],
            )
            .await
            .context("Could not update position owner")?;
        client
            .execute(
                "INSERT INTO position_versions(
                    chain_id, pool_id, position_id, slot, \"timestamp\", \"owner\", liquidity
                )
                SELECT $1, $2, $3, $4, $5, \"owner\", liquidity
                FROM positions WHERE chain_id = $1 AND pool_id = $2 AND id = $3
                ON CONFLICT (chain_id, pool_id, position_id, slot) DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    \"owner\" = EXCLUDED.\"owner\"",
                &[
                    &chain_id,
                    &pool_id,
                    &id,
                    &native_u64_to_wrapped_u64(slot)?,
                    &timestamp,
                ],
            )
            .await
            .context("Could not insert position owner version")?;
        Ok(())
    }

    pub async fn begin_indexing(&self) -> anyhow::Result<BatchDb> {
        let client = self.pool.get().await?;
        client.execute("BEGIN", &[]).await?;
        Ok(BatchDb(client))
    }
}

pub struct PositionOwner {
    pub pool_id: Address,
    pub id: Address,
    pub mint: Address,
    pub owner: Address,
}

pub struct BatchDb(deadpool_postgres::Client);

impl BatchDb {
    pub async fn update_checkpointing(
        &self,
        chain_id: i32,
        pool: Address,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO indexing_checkpoints(
                    chain_id, pool, last_success_slot, last_updated, last_success_timestamp
                ) VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, pool) DO UPDATE SET
                    last_success_slot = GREATEST(indexing_checkpoints.last_success_slot, EXCLUDED.last_success_slot),
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = GREATEST(indexing_checkpoints.last_success_timestamp, EXCLUDED.last_success_timestamp)", &[
                &chain_id,
                &pool,
                &native_u64_to_wrapped_u64(slot)?,
                &Utc::now().naive_utc(),
                &timestamp,
            ])
            .await?;
        Ok(())
    }

    pub async fn ensure_tokens_exist(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        chain_id: i32,
        addresses: Vec<Address>,
    ) -> anyhow::Result<()> {
        if addresses.is_empty() {
            return Ok(());
        }

        let rows = self
            .0
            .query(
                "SELECT UNNEST($2::BYTEA[]) AS \"address\"
                EXCEPT
                SELECT \"address\" FROM tokens WHERE chain_id = $1",
                &[&chain_id, &addresses],
            )
            .await
            .context("Could not select missing token addresses")?;

        let mut missing: HashSet<Address> = HashSet::new();
        for row in rows {
            missing.insert(row.try_get("address")?);
        }
        if missing.is_empty() {
            return Ok(());
        }

        let metadata = chain_adapter_client
            .fetch_tokens_metadata(missing.clone())
            .await
            .with_context(|| format!("Could not fetch token metadata for {missing:?}"))?;

        let mut ids = Vec::with_capacity(metadata.len());
        let mut symbols = Vec::with_capacity(metadata.len());
        let mut names = Vec::with_capacity(metadata.len());
        let mut decimals = Vec::with_capacity(metadata.len());
        for (address, meta) in metadata {
            ids.push(address);
            symbols.push(meta.symbol);
            names.push(meta.name);
            decimals.push(meta.decimals);
        }

        self.0
            .execute(
                "INSERT INTO tokens(chain_id, \"address\", symbol, \"name\", decimals)
                SELECT $1, \"address\", symbol, \"name\", decimals
                FROM UNNEST($2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::INTEGER[])
                    AS t(\"address\", symbol, \"name\", decimals)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &ids, &symbols, &names, &decimals],
            )
            .await
            .context("Could not insert tokens")?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_pool(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
        id: Address,
        token_a: Address,
        token_b: Address,
        fee: i32,
        tick_spacing: i32,
        tick: i32,
        sqrt_price: U256,
        liquidity: U256,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token_a, token_b])
            .await?;

        self.0
            .execute(
                "INSERT INTO pools(
                    chain_id, id, token_a, token_b, fee, tick_spacing, tick, sqrt_price, liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT (chain_id, id) DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &token_a,
                    &token_b,
                    &fee,
                    &tick_spacing,
                    &tick,
                    &sqrt_price,
                    &liquidity,
                ],
            )
            .await
            .context("Could not insert pool")?;

        self.insert_pool_version(chain_id, slot, timestamp, id, tick, sqrt_price, liquidity)
            .await
    }

    pub async fn update_pool_price(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
        pool_id: Address,
        tick: i32,
        sqrt_price: U256,
    ) -> anyhow::Result<()> {
        let updated = self
            .0
            .execute(
                "UPDATE pools SET tick = $3, sqrt_price = $4 WHERE chain_id = $1 AND id = $2",
                &[&chain_id, &pool_id, &tick, &sqrt_price],
            )
            .await
            .context("Could not update pool price")?;
        if updated == 0 {
            return Ok(());
        }

        let liquidity: U256 = self
            .0
            .query_one(
                "SELECT liquidity FROM pools WHERE chain_id = $1 AND id = $2",
                &[&chain_id, &pool_id],
            )
            .await?
            .try_get("liquidity")?;

        self.insert_pool_version(
            chain_id, slot, timestamp, pool_id, tick, sqrt_price, liquidity,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_pool_version(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
        pool_id: Address,
        tick: i32,
        sqrt_price: U256,
        liquidity: U256,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO pool_versions(
                    chain_id, pool_id, slot, \"timestamp\", tick, sqrt_price, liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (chain_id, pool_id, slot) DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    tick = EXCLUDED.tick,
                    sqrt_price = EXCLUDED.sqrt_price,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &chain_id,
                    &pool_id,
                    &native_u64_to_wrapped_u64(slot)?,
                    &timestamp,
                    &tick,
                    &sqrt_price,
                    &liquidity,
                ],
            )
            .await
            .context("Could not insert pool version")?;
        Ok(())
    }

    /// Idempotently create a position. `owner` is left zero and resolved later
    /// by the periodic owner resolver via the NFT holder. `position_mint` is
    /// known at bootstrap (from the decoded account) but not from events, where
    /// it is left null and backfilled by the resolver.
    #[allow(clippy::too_many_arguments)]
    pub async fn ensure_position(
        &self,
        chain_id: i32,
        pool_id: Address,
        id: Address,
        position_mint: Option<Address>,
        owner: Address,
        lower_tick: i32,
        upper_tick: i32,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO positions(
                    chain_id, pool_id, id, position_mint, lower_tick, upper_tick, \"owner\", liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, 0)
                ON CONFLICT (chain_id, pool_id, id) DO UPDATE SET
                    position_mint = COALESCE(positions.position_mint, EXCLUDED.position_mint)",
                &[
                    &chain_id,
                    &pool_id,
                    &id,
                    &position_mint,
                    &lower_tick,
                    &upper_tick,
                    &owner,
                ],
            )
            .await
            .context("Could not insert position")?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn change_position_liquidity(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
        pool_id: Address,
        id: Address,
        delta: U256,
        increase: bool,
    ) -> anyhow::Result<()> {
        let set = if increase {
            "liquidity = positions.liquidity + $4"
        } else {
            "liquidity = GREATEST(0, positions.liquidity - $4)"
        };
        self.0
            .execute(
                &format!(
                    "UPDATE positions SET {set} WHERE chain_id = $1 AND pool_id = $2 AND id = $3"
                ),
                &[&chain_id, &pool_id, &id, &delta],
            )
            .await
            .context("Could not change position liquidity")?;

        self.0
            .execute(
                "INSERT INTO position_versions(
                    chain_id, pool_id, position_id, slot, \"timestamp\", \"owner\", liquidity
                )
                SELECT $1, $2, $3, $4, $5, \"owner\", liquidity
                FROM positions WHERE chain_id = $1 AND pool_id = $2 AND id = $3
                ON CONFLICT (chain_id, pool_id, position_id, slot) DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    liquidity = EXCLUDED.liquidity",
                &[
                    &chain_id,
                    &pool_id,
                    &id,
                    &native_u64_to_wrapped_u64(slot)?,
                    &timestamp,
                ],
            )
            .await
            .context("Could not insert position version")?;
        Ok(())
    }

    pub async fn commit(&mut self) -> anyhow::Result<()> {
        self.0.execute("COMMIT", &[]).await?;
        Ok(())
    }

    pub async fn rollback(&mut self) -> anyhow::Result<()> {
        self.0.execute("ROLLBACK", &[]).await?;
        Ok(())
    }
}
