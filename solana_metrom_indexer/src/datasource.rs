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
use futures::{StreamExt, stream};
use solana_client::{
    nonblocking::rpc_client::RpcClient, rpc_client::GetConfirmedSignaturesForAddress2Config,
    rpc_client::SerializableTransaction, rpc_config::RpcTransactionConfig,
};
use solana_commitment_config::CommitmentConfig;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction_status::UiTransactionEncoding;
use tokio::sync::mpsc::Sender;
use tokio_util::sync::CancellationToken;

const SIG_PAGE_LIMIT: usize = 1000;
const TX_FETCH_CONCURRENCY: usize = 30;
const SLOT_TICK_INTERVAL: Duration = Duration::from_millis(400);
const POLL_INTERVAL: Duration = Duration::from_secs(2);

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
            CommitmentConfig::confirmed(),
        ));
        let program_id = self.program_id;
        let start_slot = self.start_slot;

        let rpc_tick = rpc.clone();
        let sender_tick = sender.clone();
        let id_tick = id.clone();
        let cancel_tick = cancel.clone();
        tokio::spawn(async move {
            slot_ticker(rpc_tick, sender_tick, id_tick, cancel_tick).await;
        });

        let rpc_tx = rpc.clone();
        let sender_tx = sender.clone();
        let id_tx = id.clone();
        let cancel_tx = cancel.clone();
        tokio::spawn(async move {
            if let Err(e) =
                tx_pump(rpc_tx, program_id, start_slot, sender_tx, id_tx, cancel_tx).await
            {
                tracing::error!("tx_pump terminated: {e:?}");
            }
        });

        Ok(())
    }

    fn update_types(&self) -> Vec<UpdateType> {
        vec![UpdateType::Transaction]
    }
}

async fn slot_ticker(
    rpc: Arc<RpcClient>,
    sender: Sender<(Update, DatasourceId)>,
    id: DatasourceId,
    cancel: CancellationToken,
) {
    let mut last_slot: u64 = 0;
    let mut interval = tokio::time::interval(SLOT_TICK_INTERVAL);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = interval.tick() => {
                let slot = match rpc.get_slot().await {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!("slot_ticker get_slot error: {e:?}");
                        continue;
                    }
                };
                if slot <= last_slot {
                    continue;
                }
                let block_time = rpc.get_block_time(slot).await.ok();
                let update = Update::BlockDetails(BlockDetails {
                    slot,
                    block_hash: None,
                    previous_block_hash: None,
                    rewards: None,
                    num_reward_partitions: None,
                    block_time,
                    block_height: None,
                });
                if sender.send((update, id.clone())).await.is_err() {
                    break;
                }
                last_slot = slot;
            }
        }
    }
}

async fn tx_pump(
    rpc: Arc<RpcClient>,
    program_id: Pubkey,
    start_slot: u64,
    sender: Sender<(Update, DatasourceId)>,
    id: DatasourceId,
    cancel: CancellationToken,
) -> anyhow::Result<()> {
    let mut before: Option<Signature> = None;
    let mut until: Option<Signature> = None;
    let mut most_recent: Option<Signature> = None;

    let tx_cfg = RpcTransactionConfig {
        encoding: Some(UiTransactionEncoding::Base64),
        commitment: Some(CommitmentConfig::confirmed()),
        max_supported_transaction_version: Some(0),
    };

    loop {
        if cancel.is_cancelled() {
            return Ok(());
        }

        let cfg = GetConfirmedSignaturesForAddress2Config {
            before,
            until,
            limit: Some(SIG_PAGE_LIMIT),
            commitment: Some(CommitmentConfig::confirmed()),
        };
        let sigs = rpc
            .get_signatures_for_address_with_config(&program_id, cfg)
            .await?;

        if sigs.is_empty() {
            before = None;
            if most_recent.is_some() {
                until = most_recent;
                most_recent = None;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
            continue;
        }

        if most_recent.is_none() {
            most_recent = Signature::from_str(&sigs[0].signature).ok();
        }

        let last = sigs.last().expect("non-empty checked above");
        let last_sig = Signature::from_str(&last.signature)?;
        let last_slot = last.slot;

        let in_range: Vec<(u64, Option<i64>, String)> = sigs
            .iter()
            .filter(|s| s.slot >= start_slot && s.err.is_none())
            .map(|s| (s.slot, s.block_time, s.signature.clone()))
            .collect();

        let rpc_clone = rpc.clone();
        let txs: Vec<_> = stream::iter(in_range)
            .map(|(slot, block_time, sig_str)| {
                let rpc = rpc_clone.clone();
                async move {
                    let sig = Signature::from_str(&sig_str).ok()?;
                    let encoded = rpc.get_transaction_with_config(&sig, tx_cfg).await.ok()?;
                    Some((slot, block_time, sig, encoded))
                }
            })
            .buffer_unordered(TX_FETCH_CONCURRENCY)
            .filter_map(|x| async move { x })
            .collect()
            .await;

        for (slot, block_time, signature, encoded) in txs {
            let Some(meta_original) = encoded.transaction.meta.clone() else {
                continue;
            };
            if meta_original.status.is_err() {
                continue;
            }
            let Some(decoded) = encoded.transaction.transaction.decode() else {
                continue;
            };
            let Ok(meta_needed) = transaction_metadata_from_original_meta(meta_original) else {
                continue;
            };
            let update = Update::Transaction(Box::new(TransactionUpdate {
                signature: *decoded.get_signature(),
                transaction: decoded,
                meta: meta_needed,
                is_vote: false,
                slot,
                index: None,
                block_time,
                block_hash: None,
            }));
            if sender.send((update, id.clone())).await.is_err() {
                return Ok(());
            }
            let _ = signature;
        }

        if last_slot < start_slot {
            before = None;
            if most_recent.is_some() {
                until = most_recent;
                most_recent = None;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
            continue;
        }

        before = Some(last_sig);
    }
}
