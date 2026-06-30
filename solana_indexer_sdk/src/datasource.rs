use std::{str::FromStr, sync::Arc, time::Duration};

use anyhow::Context;
use async_trait::async_trait;
use carbon_core::{
    datasource::{BlockDetails, Datasource, DatasourceId, TransactionUpdate, Update, UpdateType},
    error::CarbonResult,
    metrics::MetricsCollection,
    transformers::transaction_metadata_from_original_meta,
};
use futures::stream::{self, StreamExt};
use governor::DefaultDirectRateLimiter;
use solana_client::{
    nonblocking::rpc_client::RpcClient, rpc_client::GetConfirmedSignaturesForAddress2Config,
    rpc_client::SerializableTransaction, rpc_config::RpcTransactionConfig,
    rpc_response::RpcConfirmedTransactionStatusWithSignature,
};
use solana_commitment_config::CommitmentConfig;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction_status::{EncodedConfirmedTransactionWithStatusMeta, UiTransactionEncoding};
use tokio::sync::mpsc::Sender;
use tokio_util::sync::CancellationToken;

use crate::utils::SharedRateLimiter;

const SIG_PAGE_LIMIT: usize = 1000;
const CHUNK_SLOTS: u64 = 150;
const TX_FETCH_CONCURRENCY: usize = 32;
const HEAD_LAG_SLOTS: u64 = 32;
const RPC_MAX_ATTEMPTS: usize = 5;
const RPC_RETRY_BASE_DELAY: Duration = Duration::from_millis(250);

async fn with_retries<T, F, Fut>(
    label: &str,
    cancel: &CancellationToken,
    mut op: F,
) -> anyhow::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let mut attempt = 1usize;
    loop {
        match op().await {
            Ok(value) => return Ok(value),
            Err(err) => {
                if attempt >= RPC_MAX_ATTEMPTS || cancel.is_cancelled() {
                    return Err(err.context(format!("{label} failed after {attempt} attempt(s)")));
                }
                let delay = RPC_RETRY_BASE_DELAY * 2u32.pow((attempt - 1) as u32);
                tracing::warn!(
                    "{label} failed (attempt {attempt}/{RPC_MAX_ATTEMPTS}), retrying in {delay:?}: {err:?}"
                );
                tokio::time::sleep(delay).await;
                attempt += 1;
            }
        }
    }
}

/// Polls signatures for a single account and streams its transactions
/// into the Carbon pipeline (one datasource per indexed account). All RPC
/// calls go through the shared per-chain rate limiter.
pub struct SignatureDatasource {
    rpc: Arc<RpcClient>,
    address: Pubkey,
    start_slot: u64,
    rate_limiter: SharedRateLimiter,
    poll_interval: Duration,
}

impl SignatureDatasource {
    pub fn new(
        rpc: Arc<RpcClient>,
        address: Pubkey,
        start_slot: u64,
        rate_limiter: SharedRateLimiter,
        poll_interval: Duration,
    ) -> Self {
        Self {
            rpc,
            address,
            start_slot,
            rate_limiter,
            poll_interval,
        }
    }
}

#[async_trait]
impl Datasource for SignatureDatasource {
    async fn consume(
        &self,
        id: DatasourceId,
        sender: Sender<(Update, DatasourceId)>,
        cancel: CancellationToken,
        _metrics: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        if let Err(err) = run(
            self.rpc.clone(),
            self.address,
            self.start_slot,
            &self.rate_limiter,
            sender,
            id,
            cancel,
            self.poll_interval,
        )
        .await
        {
            tracing::error!("signature datasource terminated: {err:?}");
        }

        Ok(())
    }

    fn update_types(&self) -> Vec<UpdateType> {
        vec![UpdateType::Transaction]
    }
}

#[allow(clippy::too_many_arguments)]
async fn run(
    rpc: Arc<RpcClient>,
    address: Pubkey,
    start_slot: u64,
    limiter: &DefaultDirectRateLimiter,
    sender: Sender<(Update, DatasourceId)>,
    id: DatasourceId,
    cancel: CancellationToken,
    poll_interval: Duration,
) -> anyhow::Result<()> {
    let tx_cfg = RpcTransactionConfig {
        encoding: Some(UiTransactionEncoding::Base64),
        commitment: Some(CommitmentConfig::finalized()),
        max_supported_transaction_version: Some(0),
    };

    let head = with_retries("get head slot", &cancel, || async {
        limiter.until_ready().await;
        rpc.get_slot().await.map_err(anyhow::Error::from)
    })
    .await?
    .saturating_sub(HEAD_LAG_SLOTS);
    tracing::info!(head, start_slot, "Datasource started, fetched head slot");
    let mut last_seen_sig: Option<Signature> = None;

    if head >= start_slot {
        let sigs_in_range =
            collect_sigs_back_until(&rpc, limiter, &address, start_slot, &cancel).await?;
        last_seen_sig = process_chunked_forward(
            &rpc,
            limiter,
            tx_cfg,
            start_slot,
            head,
            &sigs_in_range,
            &sender,
            &id,
            &cancel,
        )
        .await?
        .or(last_seen_sig);
    }

    // If backfill didn't run or found nothing (e.g. the account was bootstrapped
    // at the current slot, so start_slot is ahead of the lagged head), anchor to
    // the latest signature. Otherwise live polling has no `until` bound and would
    // replay the account's entire signature history.
    if last_seen_sig.is_none() {
        last_seen_sig = latest_signature(&rpc, limiter, &address, &cancel).await?;
        tracing::info!(?last_seen_sig, "Anchored live polling to latest signature");
    }

    loop {
        if cancel.is_cancelled() {
            return Ok(());
        }

        let new_sigs = match collect_sigs_until(&rpc, limiter, &address, last_seen_sig, &cancel)
            .await
        {
            Ok(new_sigs) => new_sigs,
            Err(err) => {
                tracing::error!(
                    "Could not collect new signatures this poll cycle; not advancing cursor, will retry: {err:?}"
                );
                tokio::time::sleep(poll_interval).await;
                continue;
            }
        };

        let mut fetched = match fetch_transactions_concurrent(
            &rpc, limiter, tx_cfg, &new_sigs, &cancel,
        )
        .await
        {
            Ok(fetched) => fetched,
            Err(err) => {
                tracing::error!(
                    "Could not fetch transactions this poll cycle; not advancing cursor, will retry the same range: {err:?}"
                );
                tokio::time::sleep(poll_interval).await;
                continue;
            }
        };
        fetched.sort_by_key(|(slot, _, _)| *slot);

        for (slot, block_time, encoded) in fetched {
            if cancel.is_cancelled() {
                return Ok(());
            }
            if let Some(update) = encoded_to_update(slot, block_time, encoded)
                && sender.send((update, id.clone())).await.is_err()
            {
                return Ok(());
            }
        }
        if let Some(last) = new_sigs.last() {
            last_seen_sig = Signature::from_str(&last.signature).ok().or(last_seen_sig);
        }

        let head_now = with_retries("get head slot", &cancel, || async {
            limiter.until_ready().await;
            rpc.get_slot().await.map_err(anyhow::Error::from)
        })
        .await?
        .saturating_sub(HEAD_LAG_SLOTS);
        let head_block_time = with_retries("get head block time", &cancel, || async {
            limiter.until_ready().await;
            rpc.get_block_time(head_now)
                .await
                .map_err(anyhow::Error::from)
        })
        .await
        .ok();
        let watermark = Update::BlockDetails(BlockDetails {
            slot: head_now,
            block_hash: None,
            previous_block_hash: None,
            rewards: None,
            num_reward_partitions: None,
            block_time: head_block_time,
            block_height: None,
        });
        if sender.send((watermark, id.clone())).await.is_err() {
            return Ok(());
        }

        tokio::time::sleep(poll_interval).await;
    }
}

/// The account's most recent signature, used to anchor live polling so it only
/// fetches transactions newer than now rather than the whole history.
async fn latest_signature(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    address: &Pubkey,
    cancel: &CancellationToken,
) -> anyhow::Result<Option<Signature>> {
    let page = with_retries("get latest signature", cancel, || async {
        let cfg = GetConfirmedSignaturesForAddress2Config {
            before: None,
            until: None,
            limit: Some(1),
            commitment: Some(CommitmentConfig::finalized()),
        };
        limiter.until_ready().await;
        rpc.get_signatures_for_address_with_config(address, cfg)
            .await
            .map_err(anyhow::Error::from)
    })
    .await?;
    Ok(page
        .first()
        .and_then(|entry| Signature::from_str(&entry.signature).ok()))
}

async fn fetch_sig_page(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    address: &Pubkey,
    before: Option<Signature>,
    until: Option<Signature>,
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<RpcConfirmedTransactionStatusWithSignature>> {
    with_retries("get signatures for address", cancel, || async {
        let cfg = GetConfirmedSignaturesForAddress2Config {
            before,
            until,
            limit: Some(SIG_PAGE_LIMIT),
            commitment: Some(CommitmentConfig::finalized()),
        };
        limiter.until_ready().await;
        rpc.get_signatures_for_address_with_config(address, cfg)
            .await
            .map_err(anyhow::Error::from)
    })
    .await
}

async fn collect_sigs_back_until(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    address: &Pubkey,
    floor_slot: u64,
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<RpcConfirmedTransactionStatusWithSignature>> {
    let mut collected: Vec<RpcConfirmedTransactionStatusWithSignature> = vec![];
    let mut before: Option<Signature> = None;
    loop {
        if cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let page = fetch_sig_page(rpc, limiter, address, before, None, cancel).await?;
        if page.is_empty() {
            break;
        }
        let oldest = page.last().expect("non-empty checked above");
        let oldest_slot = oldest.slot;
        let oldest_sig = Signature::from_str(&oldest.signature)?;
        for s in page {
            if s.slot >= floor_slot {
                collected.push(s);
            }
        }
        tracing::info!(
            "Backfill signature scan: reached slot {oldest_slot} (floor {floor_slot}), {} signatures collected so far",
            collected.len()
        );
        if oldest_slot < floor_slot {
            break;
        }
        before = Some(oldest_sig);
    }
    collected.reverse();
    Ok(collected)
}

async fn collect_sigs_until(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    address: &Pubkey,
    until: Option<Signature>,
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<RpcConfirmedTransactionStatusWithSignature>> {
    let mut collected: Vec<RpcConfirmedTransactionStatusWithSignature> = vec![];
    let mut before: Option<Signature> = None;
    loop {
        if cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let page = fetch_sig_page(rpc, limiter, address, before, until, cancel).await?;
        if page.is_empty() {
            break;
        }
        let oldest_sig =
            Signature::from_str(&page.last().expect("non-empty checked above").signature)?;
        let page_full = page.len() == SIG_PAGE_LIMIT;
        collected.extend(page);
        if !page_full {
            break;
        }
        before = Some(oldest_sig);
    }
    collected.reverse();
    Ok(collected)
}

#[allow(clippy::too_many_arguments)]
async fn process_chunked_forward(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    tx_cfg: RpcTransactionConfig,
    start_slot: u64,
    head: u64,
    sigs: &[RpcConfirmedTransactionStatusWithSignature],
    sender: &Sender<(Update, DatasourceId)>,
    id: &DatasourceId,
    cancel: &CancellationToken,
) -> anyhow::Result<Option<Signature>> {
    let mut last_seen: Option<Signature> = None;
    let mut sig_idx = 0;
    let mut cursor = start_slot;
    let span = head.saturating_sub(start_slot).max(1);
    let mut last_logged_pct = u64::MAX;
    while cursor <= head {
        if cancel.is_cancelled() {
            return Ok(last_seen);
        }
        let chunk_end = (cursor + CHUNK_SLOTS - 1).min(head);

        let chunk_start_idx = sig_idx;
        while sig_idx < sigs.len() && sigs[sig_idx].slot <= chunk_end {
            sig_idx += 1;
        }
        let chunk = &sigs[chunk_start_idx..sig_idx];

        let pct = chunk_end.saturating_sub(start_slot).saturating_mul(100) / span;
        if pct != last_logged_pct || !chunk.is_empty() {
            last_logged_pct = pct;
            tracing::info!(
                "Backfill {pct}% — slot {chunk_end}/{head}, {} signatures in chunk{}",
                chunk.len(),
                chunk
                    .last()
                    .and_then(|s| s.block_time)
                    .map(|t| format!(", block time {t}"))
                    .unwrap_or_default(),
            );
        }

        if chunk.is_empty() {
            cursor = chunk_end.saturating_add(1);
            continue;
        }

        let mut fetched =
            fetch_transactions_concurrent(rpc, limiter, tx_cfg, chunk, cancel).await?;
        fetched.sort_by_key(|(slot, _, _)| *slot);

        for (slot, block_time, encoded) in fetched {
            if cancel.is_cancelled() {
                return Ok(last_seen);
            }
            if let Some(update) = encoded_to_update(slot, block_time, encoded)
                && sender.send((update, id.clone())).await.is_err()
            {
                return Ok(last_seen);
            }
        }

        if let Some(chunk_block_time) = chunk.last().and_then(|s| s.block_time) {
            let watermark = Update::BlockDetails(BlockDetails {
                slot: chunk_end,
                block_hash: None,
                previous_block_hash: None,
                rewards: None,
                num_reward_partitions: None,
                block_time: Some(chunk_block_time),
                block_height: None,
            });
            if sender.send((watermark, id.clone())).await.is_err() {
                return Ok(last_seen);
            }
        }

        if let Some(last) = chunk.last() {
            last_seen = Signature::from_str(&last.signature).ok().or(last_seen);
        }

        cursor = chunk_end.saturating_add(1);
    }
    Ok(last_seen)
}

async fn fetch_transactions_concurrent(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    tx_cfg: RpcTransactionConfig,
    sigs: &[RpcConfirmedTransactionStatusWithSignature],
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<(u64, Option<i64>, EncodedConfirmedTransactionWithStatusMeta)>> {
    let inputs: Vec<(String, u64, Option<i64>)> = sigs
        .iter()
        .filter(|s| s.err.is_none())
        .map(|s| (s.signature.clone(), s.slot, s.block_time))
        .collect();

    stream::iter(inputs)
        .map(|(sig_str, slot, block_time)| async move {
            let sig = Signature::from_str(&sig_str)
                .with_context(|| format!("Could not parse signature {sig_str}"))?;
            let encoded = with_retries(&format!("fetch transaction {sig}"), cancel, || async {
                limiter.until_ready().await;
                rpc.get_transaction_with_config(&sig, tx_cfg)
                    .await
                    .map_err(anyhow::Error::from)
            })
            .await?;
            anyhow::Ok((slot, block_time, encoded))
        })
        .buffer_unordered(TX_FETCH_CONCURRENCY)
        .collect::<Vec<anyhow::Result<_>>>()
        .await
        .into_iter()
        .collect()
}

fn encoded_to_update(
    slot: u64,
    block_time: Option<i64>,
    encoded: EncodedConfirmedTransactionWithStatusMeta,
) -> Option<Update> {
    let meta_original = encoded.transaction.meta.clone()?;
    if meta_original.status.is_err() {
        return None;
    }
    let decoded = encoded.transaction.transaction.decode()?;
    let meta_needed = transaction_metadata_from_original_meta(meta_original).ok()?;
    Some(Update::Transaction(Box::new(TransactionUpdate {
        signature: *decoded.get_signature(),
        transaction: decoded,
        meta: meta_needed,
        is_vote: false,
        slot,
        block_time,
        block_hash: None,
    })))
}
