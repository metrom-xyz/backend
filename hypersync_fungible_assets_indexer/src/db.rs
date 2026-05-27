use anyhow::Context;
use chrono::{Duration, NaiveDateTime};
use metrom_commons::{db, types::address::Address};

use crate::batch_db::BatchDb;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

#[derive(Debug, Clone)]
pub struct TokenState {
    pub token: Address,
    pub last_indexed_block: i64,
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

    pub async fn active_tokens(&self, chain_id: i32) -> anyhow::Result<Vec<TokenState>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT token, last_indexed_block
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND active = TRUE",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not load active tokens for chain {chain_id}"))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(TokenState {
                token: row.try_get("token")?,
                last_indexed_block: row.try_get("last_indexed_block")?,
            });
        }
        Ok(out)
    }

    pub async fn token_has_relevant_campaign(
        &self,
        chain_id: i32,
        token: Address,
        cooldown: Duration,
    ) -> anyhow::Result<bool> {
        let cutoff = chrono::Utc::now().naive_utc() - cooldown;
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM indexing_tasks
                    WHERE chain_id = $1 AND token = $2 AND to_time > $3
                ) AS has_active",
                &[&chain_id, &token, &cutoff],
            )
            .await
            .with_context(|| {
                format!("Could not check relevant campaigns for token {token} on chain {chain_id}")
            })?;
        Ok(row.try_get("has_active")?)
    }

    pub async fn token_indexing_windows(
        &self,
        chain_id: i32,
        token: Address,
    ) -> anyhow::Result<Vec<(NaiveDateTime, NaiveDateTime)>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT from_time, to_time FROM indexing_tasks
                WHERE chain_id = $1 AND token = $2",
                &[&chain_id, &token],
            )
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((row.try_get("from_time")?, row.try_get("to_time")?));
        }
        Ok(out)
    }

    pub async fn upsert_checkpoint(&self, chain_id: i32, token: Address) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_checkpoints (chain_id, token)
                VALUES ($1, $2)
                ON CONFLICT (chain_id, token) DO UPDATE SET active = TRUE",
                &[&chain_id, &token],
            )
            .await
            .with_context(|| {
                format!("Could not upsert checkpoint for token {token} on chain {chain_id}")
            })?;
        Ok(())
    }

    pub async fn upsert_indexing_task(
        &self,
        chain_id: i32,
        token: Address,
        campaign_id: alloy::primitives::B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_tasks (chain_id, token, campaign_id, from_time, to_time)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, token, campaign_id) DO UPDATE
                SET from_time = EXCLUDED.from_time,
                    to_time   = EXCLUDED.to_time",
                &[&chain_id, &token, &campaign_id.as_slice(), &from_time, &to_time],
            )
            .await
            .with_context(|| {
                format!("Could not upsert indexing task for token {token} on chain {chain_id}")
            })?;
        Ok(())
    }

    pub async fn mark_paused(&self, chain_id: i32, token: Address) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE indexing_checkpoints SET active = FALSE
                WHERE chain_id = $1 AND token = $2",
                &[&chain_id, &token],
            )
            .await?;
        Ok(())
    }

    pub async fn begin_batch(&self, chain_id: i32) -> anyhow::Result<BatchDb> {
        BatchDb::new(chain_id, self.pool.get().await?).await
    }

    pub async fn compact_transfers(
        &self,
        chain_id: i32,
        relevance_cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        let tokens = self.known_tokens(chain_id).await?;
        let mut total = 0u64;
        for token in tokens {
            let deleted = self
                .compact_token(chain_id, token, relevance_cutoff)
                .await
                .with_context(|| {
                    format!("Could not compact token {token} on chain {chain_id}")
                })?;
            total += deleted;
        }
        Ok(total)
    }

    async fn known_tokens(&self, chain_id: i32) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT token FROM indexing_checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not list known tokens for chain {chain_id}"))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row.try_get("token")?);
        }
        Ok(out)
    }

    async fn compact_token(
        &self,
        chain_id: i32,
        token: Address,
        relevance_cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;

        let tear_floor: Option<i64> = tx
            .query_one(
                "SELECT MAX(t.block_number) AS tear_floor
                FROM transfers t
                WHERE t.chain_id = $1 AND t.token = $2
                  AND NOT EXISTS (
                    SELECT 1 FROM indexing_tasks i
                    WHERE i.chain_id = t.chain_id AND i.token = t.token
                      AND t.block_time BETWEEN i.from_time AND i.to_time
                      AND i.to_time > $3
                  )",
                &[&chain_id, &token, &relevance_cutoff],
            )
            .await?
            .try_get("tear_floor")?;

        let Some(floor) = tear_floor else {
            return Ok(0);
        };

        tx.execute(
            "DELETE FROM balance_snapshots WHERE chain_id = $1 AND token = $2",
            &[&chain_id, &token],
        )
        .await?;

        tx.execute(
            "INSERT INTO balance_snapshots (chain_id, token, account, snapshot_block, balance)
            WITH deltas_after AS (
                SELECT to_address   AS account,  value AS delta
                FROM transfers
                WHERE chain_id = $1 AND token = $2 AND block_number > $3
                UNION ALL
                SELECT from_address AS account, -value AS delta
                FROM transfers
                WHERE chain_id = $1 AND token = $2 AND block_number > $3
            ),
            net AS (
                SELECT account, SUM(delta) AS d FROM deltas_after GROUP BY account
            )
            SELECT $1, $2, b.account, $3::BIGINT,
                   (b.balance - COALESCE(net.d, 0))::NUMERIC
            FROM balances b
            LEFT JOIN net ON net.account = b.account
            WHERE b.chain_id = $1 AND b.token = $2
              AND (b.balance - COALESCE(net.d, 0)) > 0",
            &[&chain_id, &token, &floor],
        )
        .await?;

        let deleted = tx
            .execute(
                "DELETE FROM transfers t
                WHERE t.chain_id = $1 AND t.token = $2
                  AND NOT EXISTS (
                    SELECT 1 FROM indexing_tasks i
                    WHERE i.chain_id = t.chain_id AND i.token = t.token
                      AND t.block_time BETWEEN i.from_time AND i.to_time
                      AND i.to_time > $3
                  )",
                &[&chain_id, &token, &relevance_cutoff],
            )
            .await?;

        tx.commit().await?;
        Ok(deleted)
    }

    pub async fn delete_stale_tasks(
        &self,
        chain_id: i32,
        relevance_cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        let deleted = self
            .pool
            .get()
            .await?
            .execute(
                "DELETE FROM indexing_tasks
                WHERE chain_id = $1 AND to_time <= $2",
                &[&chain_id, &relevance_cutoff],
            )
            .await
            .with_context(|| format!("Could not delete stale tasks for chain {chain_id}"))?;
        Ok(deleted)
    }

    pub async fn chain_stats(&self, chain_id: i32) -> anyhow::Result<ChainStats> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    COUNT(*) FILTER (WHERE active)        AS active_tokens,
                    COUNT(*) FILTER (WHERE NOT active)    AS paused_tokens,
                    COALESCE(MIN(last_indexed_block) FILTER (WHERE active), 0) AS min_indexed,
                    COALESCE(MAX(last_indexed_block) FILTER (WHERE active), 0) AS max_indexed
                FROM indexing_checkpoints
                WHERE chain_id = $1",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not fetch stats for chain {chain_id}"))?;
        Ok(ChainStats {
            active_tokens: row.try_get::<_, i64>("active_tokens")? as u64,
            paused_tokens: row.try_get::<_, i64>("paused_tokens")? as u64,
            min_indexed_block: row.try_get::<_, i64>("min_indexed")?,
            max_indexed_block: row.try_get::<_, i64>("max_indexed")?,
        })
    }
}

pub struct ChainStats {
    pub active_tokens: u64,
    pub paused_tokens: u64,
    pub min_indexed_block: i64,
    pub max_indexed_block: i64,
}
