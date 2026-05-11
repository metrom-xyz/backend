use std::{str::FromStr, sync::Arc, time::Duration};

use async_trait::async_trait;
use carbon_core::{
    datasource::{
        BlockDetails, Datasource, DatasourceId, TransactionUpdate, Update, UpdateType,
    },
    error::CarbonResult,
    metrics::MetricsCollection,
    transformers::transaction_metadata_from_original_meta,
};
use futures::stream::{self, StreamExt};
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

const SIG_PAGE_LIMIT: usize = 1000;
const CHUNK_SLOTS: u64 = 150;
const POLL_INTERVAL: Duration = Duration::from_secs(2);
const TX_FETCH_CONCURRENCY: usize = 32;
const HEAD_LAG_SLOTS: u64 = 32;

pub struct MetromIndexerDatasource {
    rpc_url: String,
    program_id: Pubkey,
    start_slot: u64,
}

impl MetromIndexerDatasource {
    pub fn new(rpc_url: String, program_id: Pubkey, start_slot: u64) -> Self {
        Self {
            rpc_url,
            program_id,
            start_slot,
        }
    }
}

#[async_trait]
impl Datasource for MetromIndexerDatasource {
    async fn consume(
        &self,
        id: DatasourceId,
        sender: Sender<(Update, DatasourceId)>,
        cancel: CancellationToken,
        _metrics: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        let rpc = Arc::new(RpcClient::new_with_commitment(
            self.rpc_url.clone(),
            CommitmentConfig::finalized(),
        ));
        let program_id = self.program_id;
        let start_slot = self.start_slot;

        tokio::spawn(async move {
            if let Err(err) = run(rpc, program_id, start_slot, sender, id, cancel).await {
                tracing::error!("metrom indexer datasource terminated: {err:?}");
            }
        });

        Ok(())
    }

    fn update_types(&self) -> Vec<UpdateType> {
        vec![UpdateType::Transaction]
    }
}

async fn run(
    rpc: Arc<RpcClient>,
    program_id: Pubkey,
    start_slot: u64,
    sender: Sender<(Update, DatasourceId)>,
    id: DatasourceId,
    cancel: CancellationToken,
) -> anyhow::Result<()> {
    let tx_cfg = RpcTransactionConfig {
        encoding: Some(UiTransactionEncoding::Base64),
        commitment: Some(CommitmentConfig::finalized()),
        max_supported_transaction_version: Some(0),
    };

    let head = rpc.get_slot().await?.saturating_sub(HEAD_LAG_SLOTS);
    tracing::info!(head, start_slot, "Datasource started, fetched head slot");
    let mut last_seen_sig: Option<Signature> = None;

    if head >= start_slot {
        tracing::info!(
            from = start_slot,
            to = head,
            "Backfill: collecting program signatures"
        );
        let sigs_in_range = collect_sigs_back_until(&rpc, &program_id, start_slot, &cancel).await?;
        tracing::info!(
            sigs = sigs_in_range.len(),
            "Backfill: signature collection complete, starting chunked forward processing"
        );
        last_seen_sig = process_chunked_forward(
            &rpc,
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
        tracing::info!("Backfill: complete, switching to live polling");
    } else {
        tracing::info!(
            head,
            start_slot,
            "Head slot is behind start_slot, skipping backfill"
        );
    }

    loop {
        if cancel.is_cancelled() {
            return Ok(());
        }

        let new_sigs = collect_sigs_until(&rpc, &program_id, last_seen_sig, &cancel).await?;
        if !new_sigs.is_empty() {
            tracing::info!(
                new_sigs = new_sigs.len(),
                "Live polling: new signatures fetched"
            );
        }
        let mut fetched =
            fetch_transactions_concurrent(&rpc, tx_cfg, &new_sigs, &cancel).await;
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
            last_seen_sig = Signature::from_str(&last.signature)
                .ok()
                .or(last_seen_sig);
        }

        let head_now = rpc.get_slot().await?.saturating_sub(HEAD_LAG_SLOTS);
        let head_block_time = rpc.get_block_time(head_now).await.ok();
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

        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

async fn collect_sigs_back_until(
    rpc: &RpcClient,
    program_id: &Pubkey,
    floor_slot: u64,
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<RpcConfirmedTransactionStatusWithSignature>> {
    let mut collected: Vec<RpcConfirmedTransactionStatusWithSignature> = vec![];
    let mut before: Option<Signature> = None;
    let mut page_idx: usize = 0;
    loop {
        if cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let cfg = GetConfirmedSignaturesForAddress2Config {
            before,
            until: None,
            limit: Some(SIG_PAGE_LIMIT),
            commitment: Some(CommitmentConfig::finalized()),
        };
        let page = rpc
            .get_signatures_for_address_with_config(program_id, cfg)
            .await?;
        if page.is_empty() {
            tracing::info!(
                pages_fetched = page_idx,
                collected = collected.len(),
                "Backfill: reached end of signature history"
            );
            break;
        }
        let oldest = page.last().expect("non-empty checked above");
        let oldest_slot = oldest.slot;
        let oldest_sig = Signature::from_str(&oldest.signature)?;
        let page_len = page.len();
        let mut kept_in_page: usize = 0;
        for s in page {
            if s.slot >= floor_slot {
                collected.push(s);
                kept_in_page += 1;
            }
        }
        page_idx += 1;
        tracing::info!(
            page = page_idx,
            page_len,
            kept = kept_in_page,
            total_collected = collected.len(),
            oldest_slot,
            floor_slot,
            "Backfill: fetched signature page"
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
    program_id: &Pubkey,
    until: Option<Signature>,
    cancel: &CancellationToken,
) -> anyhow::Result<Vec<RpcConfirmedTransactionStatusWithSignature>> {
    let mut collected: Vec<RpcConfirmedTransactionStatusWithSignature> = vec![];
    let mut before: Option<Signature> = None;
    loop {
        if cancel.is_cancelled() {
            return Ok(vec![]);
        }
        let cfg = GetConfirmedSignaturesForAddress2Config {
            before,
            until,
            limit: Some(SIG_PAGE_LIMIT),
            commitment: Some(CommitmentConfig::finalized()),
        };
        let page = rpc
            .get_signatures_for_address_with_config(program_id, cfg)
            .await?;
        if page.is_empty() {
            break;
        }
        let oldest_sig = Signature::from_str(&page.last().expect("non-empty checked above").signature)?;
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
    tx_cfg: RpcTransactionConfig,
    start_slot: u64,
    head: u64,
    sigs: &[RpcConfirmedTransactionStatusWithSignature],
    sender: &Sender<(Update, DatasourceId)>,
    id: &DatasourceId,
    cancel: &CancellationToken,
) -> anyhow::Result<Option<Signature>> {
    let total_slots = head.saturating_sub(start_slot).saturating_add(1);
    let total_chunks = total_slots.div_ceil(CHUNK_SLOTS);
    tracing::info!(
        start_slot,
        head,
        total_slots,
        total_chunks,
        sigs = sigs.len(),
        "Forward processing: starting"
    );
    let mut last_seen: Option<Signature> = None;
    let mut sig_idx = 0;
    let mut cursor = start_slot;
    let mut chunk_idx: u64 = 0;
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

        chunk_idx += 1;
        if chunk_idx % 100 == 0 || !chunk.is_empty() {
            tracing::info!(
                chunk = chunk_idx,
                total_chunks,
                cursor,
                chunk_end,
                chunk_sigs = chunk.len(),
                "Forward processing: chunk"
            );
        }

        let mut fetched =
            fetch_transactions_concurrent(rpc, tx_cfg, chunk, cancel).await;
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

        let chunk_block_time = match chunk.last().and_then(|s| s.block_time) {
            Some(bt) => Some(bt),
            None => rpc.get_block_time(chunk_end).await.ok(),
        };
        let watermark = Update::BlockDetails(BlockDetails {
            slot: chunk_end,
            block_hash: None,
            previous_block_hash: None,
            rewards: None,
            num_reward_partitions: None,
            block_time: chunk_block_time,
            block_height: None,
        });
        if sender.send((watermark, id.clone())).await.is_err() {
            return Ok(last_seen);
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
    tx_cfg: RpcTransactionConfig,
    sigs: &[RpcConfirmedTransactionStatusWithSignature],
    cancel: &CancellationToken,
) -> Vec<(u64, Option<i64>, EncodedConfirmedTransactionWithStatusMeta)> {
    let inputs: Vec<(String, u64, Option<i64>)> = sigs
        .iter()
        .filter(|s| s.err.is_none())
        .map(|s| (s.signature.clone(), s.slot, s.block_time))
        .collect();

    stream::iter(inputs)
        .map(|(sig_str, slot, block_time)| async move {
            if cancel.is_cancelled() {
                return None;
            }
            let sig = match Signature::from_str(&sig_str) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("Could not parse signature {sig_str}: {err:?}");
                    return None;
                }
            };
            match rpc.get_transaction_with_config(&sig, tx_cfg).await {
                Ok(encoded) => Some((slot, block_time, encoded)),
                Err(err) => {
                    tracing::warn!("Could not fetch transaction {sig}: {err:?}");
                    None
                }
            }
        })
        .buffer_unordered(TX_FETCH_CONCURRENCY)
        .filter_map(|x| async move { x })
        .collect()
        .await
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
        index: None,
        block_time,
        block_hash: None,
    })))
}
