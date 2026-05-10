use std::sync::Arc;

use anchor_lang::{
    InstructionData, ToAccountMetas,
    prelude::{Pubkey, system_program},
};
use anyhow::Context;
use chrono::Utc;
use futures::FutureExt;
use metrom_chain_adapter_commons::{DistributeRewardsBundle, SetMinimumTokenRateBundle};
use metrom_commons::cron_scheduler::CronScheduler;
use solana_client::{nonblocking::rpc_client::RpcClient, rpc_config::RpcSendTransactionConfig};
use solana_commitment_config::{CommitmentConfig, CommitmentLevel};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_message::{VersionedMessage, v0::Message};
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_transaction_status_client_types::TransactionConfirmationStatus;
use tokio::sync::Mutex;
use tracing::Instrument;

use crate::metrom::{
    self,
    client::{accounts, args},
};
use crate::types::transactions::{Transaction, Tx, UpdatedTransaction};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

pub struct TransactionsManager {
    state_lock: Arc<Mutex<()>>,
    chain_id: i32,
    db: Arc<Db>,
    metrom_program_id: Pubkey,
    rpc: Arc<RpcClient>,
    payer: Arc<Keypair>,
    max_campaign_updates_per_transaction: usize,
    min_resubmission_time_seconds: i64,
}

impl TransactionsManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        metrom_program_id: Pubkey,
        rpc: Arc<RpcClient>,
        payer: Arc<Keypair>,
        max_campaign_updates_per_transaction: usize,
        min_resubmission_time_seconds: i64,
    ) -> Self {
        Self {
            state_lock: Arc::new(Mutex::new(())),
            chain_id,
            db,
            metrom_program_id,
            rpc,
            payer,
            max_campaign_updates_per_transaction,
            min_resubmission_time_seconds,
        }
    }

    pub async fn start_background_checker(self: Arc<Self>, schedule: String) {
        CronScheduler::start(schedule, (), move |_, _| {
            let this = self.clone();
            async move {
                if let Err(err) = this.refresh_transactions().await {
                    tracing::error!("Could not refresh transactions state: {err:?}");
                }
            }
            .in_current_span()
            .boxed()
        })
        .expect("Could not start transactions refresh task")
        .in_current_span()
        .await
        .expect("The refresh task stopped")
        .expect("The refresh task stopped");
    }

    async fn refresh_transactions(&self) -> anyhow::Result<()> {
        let transactions = self
            .db
            .get_transactions(self.chain_id)
            .await
            .context("Could not get transactions from the database")?;

        if transactions.is_empty() {
            tracing::info!("No currently active transaction, skipping refresh");
            return Ok(());
        }

        let current_block_height = self
            .rpc
            .get_block_height_with_commitment(CommitmentConfig::confirmed())
            .await
            .context("Could not fetch current block height")?;

        let signatures: Vec<Signature> = transactions.iter().map(|t| t.signature).collect();
        let statuses = self
            .rpc
            .get_signature_statuses_with_history(&signatures)
            .await
            .context("Could not fetch signature statuses")?
            .value;

        let mut deletable_signatures: Vec<Signature> = vec![];
        let mut updated_transaction: Option<UpdatedTransaction> = None;
        let mut already_resigned = false;

        for (transaction, status) in transactions.iter().zip(statuses) {
            match status {
                Some(s) if s.err.is_some() => {
                    tracing::error!(
                        "Transaction with signature {} failed on-chain, not resubmitting",
                        transaction.signature
                    );
                    deletable_signatures.push(transaction.signature);
                }
                Some(s) => {
                    let finalized = matches!(
                        s.confirmation_status,
                        Some(TransactionConfirmationStatus::Finalized)
                    );
                    if !finalized {
                        tracing::info!(
                            "Transaction with signature {} not yet finalized (status {:?}), waiting",
                            transaction.signature,
                            s.confirmation_status
                        );
                        continue;
                    }
                    tracing::info!(
                        "Transaction with signature {} finalized on-chain",
                        transaction.signature
                    );
                    deletable_signatures.push(transaction.signature);
                }
                None => {
                    let blockhash_expired = current_block_height > transaction.last_valid_block_height;
                    let resubmission_time_passed = (Utc::now().naive_utc()
                        - transaction.broadcasted_at)
                        .num_seconds()
                        >= self.min_resubmission_time_seconds;
                    if !blockhash_expired && !resubmission_time_passed {
                        tracing::info!(
                            "Transaction with signature {} still pending (blockhash valid, not enough time passed), waiting",
                            transaction.signature
                        );
                        continue;
                    }
                    if already_resigned {
                        tracing::info!(
                            "Transaction with signature {} eligible for resign, but a resign already happened this tick",
                            transaction.signature
                        );
                        continue;
                    }
                    match self.resign_and_rebroadcast(transaction).await {
                        Ok(updated) => {
                            tracing::info!(
                                "Replacement transaction with signature {} successfully submitted (replacing {})",
                                updated.new_signature,
                                updated.old_signature
                            );
                            updated_transaction = Some(updated);
                            already_resigned = true;
                        }
                        Err(err) => {
                            tracing::error!(
                                "Could not resign and rebroadcast transaction with signature {}: {:?}",
                                transaction.signature,
                                err
                            );
                        }
                    }
                }
            }
        }

        if !deletable_signatures.is_empty() || updated_transaction.is_some() {
            self.db
                .update_transactions(self.chain_id, deletable_signatures, updated_transaction)
                .await
                .context("Could not update the transactions in the database")?;
        }

        Ok(())
    }

    async fn resign_and_rebroadcast(
        &self,
        transaction: &Transaction,
    ) -> anyhow::Result<UpdatedTransaction> {
        let instructions = transaction
            .body
            .to_instructions()
            .context("Could not decode stored instructions")?;
        let payer = transaction
            .body
            .payer()
            .context("Could not decode stored payer pubkey")?;

        let (signature, last_valid_block_height) =
            self.sign_and_send(payer, &instructions).await?;

        Ok(UpdatedTransaction {
            old_signature: transaction.signature,
            new_signature: signature,
            new_body: transaction.body.clone(),
            new_last_valid_block_height: last_valid_block_height,
            new_broadcasted_at: Utc::now().naive_utc(),
        })
    }

    async fn sign_and_send(
        &self,
        payer: Pubkey,
        instructions: &[Instruction],
    ) -> anyhow::Result<(Signature, u64)> {
        let (blockhash, last_valid_block_height) = self
            .rpc
            .get_latest_blockhash_with_commitment(CommitmentConfig::confirmed())
            .await
            .context("Could not fetch latest blockhash")?;

        let message = Message::try_compile(&payer, instructions, &[], blockhash)
            .context("Could not compile transaction message")?;
        let versioned_message = VersionedMessage::V0(message);
        let signers: &[&Keypair] = &[self.payer.as_ref()];
        let tx = VersionedTransaction::try_new(versioned_message, signers)
            .context("Could not sign transaction")?;

        let signature = self
            .rpc
            .send_transaction_with_config(
                &tx,
                RpcSendTransactionConfig {
                    skip_preflight: false,
                    preflight_commitment: Some(CommitmentLevel::Confirmed),
                    encoding: None,
                    max_retries: None,
                    min_context_slot: None,
                },
            )
            .await
            .context("Could not broadcast the transaction on-chain")?;

        Ok((signature, last_valid_block_height))
    }

    async fn send_transactions(
        &self,
        instruction_groups: Vec<Vec<Instruction>>,
    ) -> anyhow::Result<()> {
        let _lock = self.state_lock.lock().await;

        let payer_pubkey = self.payer.pubkey();

        for instructions in instruction_groups.into_iter() {
            let (signature, last_valid_block_height) =
                self.sign_and_send(payer_pubkey, &instructions).await?;

            let body = Tx::from_instructions(payer_pubkey, &instructions);
            self.db
                .insert_transaction(
                    self.chain_id,
                    Transaction {
                        signature,
                        body,
                        last_valid_block_height,
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                )
                .await
                .context("Could not insert the transaction on the database")?;

            tracing::info!("Transaction with signature {} acknowledged", signature);
        }

        Ok(())
    }

    pub async fn update_campaigns(
        &self,
        updates: Vec<DistributeRewardsBundle>,
    ) -> anyhow::Result<()> {
        let mut groups = vec![];
        for chunk in updates.chunks(self.max_campaign_updates_per_transaction) {
            let mut instructions = vec![];
            for distribution in chunk {
                instructions.push(Instruction {
                    program_id: self.metrom_program_id,
                    accounts: accounts::DistributeRewards {
                        signer: self.payer.pubkey(),
                        state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                        campaign: distribution.campaign_id.0.into(),
                    }
                    .to_account_metas(None),
                    data: args::DistributeRewards {
                        root: distribution.root.0,
                        data_hash: distribution.data.0,
                    }
                    .data(),
                });
            }
            groups.push(instructions);
        }
        self.send_transactions(groups).await
    }

    pub async fn update_token_rates(
        &self,
        reward_token_updates: Vec<SetMinimumTokenRateBundle>,
        fee_token_updates: Vec<SetMinimumTokenRateBundle>,
    ) -> anyhow::Result<()> {
        let mut instructions = vec![];

        for update in reward_token_updates {
            let mint: Pubkey = update
                .token_address
                .as_b256()
                .context("Inconsistent address type, expected 256 bits")?
                .0
                .0
                .into();

            instructions.push(Instruction {
                program_id: self.metrom_program_id,
                accounts: accounts::SetMinimumRewardTokenRate {
                    signer: self.payer.pubkey(),
                    state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                    mint,
                    minimum_reward_token_rate: Pubkey::find_program_address(
                        &[b"minimum_reward_token_rate", mint.as_ref()],
                        &metrom::ID,
                    )
                    .0,
                    system_program: system_program::ID,
                }
                .to_account_metas(None),
                data: args::SetMinimumRewardTokenRate {
                    minimum_rate: update.minimum_rate.try_into().with_context(|| {
                        format!(
                            "Invalid new minimum rate {}: should fit in 64 bits",
                            update.minimum_rate
                        )
                    })?,
                }
                .data(),
            });
        }

        for update in fee_token_updates {
            let mint: Pubkey = update
                .token_address
                .as_b256()
                .context("Inconsistent address type, expected 256 bits")?
                .0
                .0
                .into();

            instructions.push(Instruction {
                program_id: self.metrom_program_id,
                accounts: accounts::SetMinimumRewardTokenRate {
                    signer: self.payer.pubkey(),
                    state: Pubkey::find_program_address(&[b"state"], &metrom::ID).0,
                    mint,
                    minimum_reward_token_rate: Pubkey::find_program_address(
                        &[b"minimum_fee_token_rate", mint.as_ref()],
                        &metrom::ID,
                    )
                    .0,
                    system_program: system_program::ID,
                }
                .to_account_metas(None),
                data: args::SetMinimumRewardTokenRate {
                    minimum_rate: update.minimum_rate.try_into().with_context(|| {
                        format!(
                            "Invalid new minimum rate {}: should fit in 64 bits",
                            update.minimum_rate
                        )
                    })?,
                }
                .data(),
            });
        }

        self.send_transactions(vec![instructions]).await
    }
}

#[cfg(test)]
mod test {
    use base64::Engine;
    use chrono::Duration;
    use serde_json::{Value, json};
    use solana_hash::Hash;
    use solana_instruction::AccountMeta;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, method, path},
    };

    use super::*;

    struct EchoSendTransaction;

    impl wiremock::Respond for EchoSendTransaction {
        fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let encoded = body["params"][0].as_str().unwrap();
            let tx_bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap();
            let tx: VersionedTransaction = bincode::deserialize(&tx_bytes).unwrap();
            let signature = tx.signatures[0];
            ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 0,
                "result": signature.to_string()
            }))
        }
    }

    async fn mock_send_transaction_echo(server: &MockServer) {
        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_partial_json(json!({ "method": "sendTransaction" })))
            .respond_with(EchoSendTransaction)
            .up_to_n_times(1)
            .mount(server)
            .await;
    }

    async fn mock_solana_method(server: &MockServer, rpc_method: &str, result: Value) {
        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_partial_json(json!({ "method": rpc_method })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 0,
                "result": result
            })))
            .up_to_n_times(1)
            .mount(server)
            .await;
    }

    fn unique_signature() -> Signature {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut bytes = [0u8; 64];
        bytes[..8].copy_from_slice(&n.to_le_bytes());
        Signature::from(bytes)
    }

    async fn mock_solana_failure(server: &MockServer, rpc_method: &str, message: &str) {
        Mock::given(method("POST"))
            .and(path("/"))
            .and(body_partial_json(json!({ "method": rpc_method })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 0,
                "error": {"code": -32000, "message": message}
            })))
            .up_to_n_times(1)
            .mount(server)
            .await;
    }

    fn dummy_tx_body(payer: Pubkey) -> Tx {
        Tx::from_instructions(
            payer,
            &[Instruction {
                program_id: Pubkey::new_unique(),
                accounts: vec![AccountMeta {
                    pubkey: payer,
                    is_signer: true,
                    is_writable: true,
                }],
                data: vec![1, 2, 3],
            }],
        )
    }

    fn make_manager(
        db: Db,
        rpc_url: String,
        payer: Arc<Keypair>,
        min_resubmission_time_seconds: i64,
    ) -> TransactionsManager {
        TransactionsManager::new(
            1,
            Arc::new(db),
            Pubkey::new_unique(),
            Arc::new(RpcClient::new(rpc_url)),
            payer,
            10,
            min_resubmission_time_seconds,
        )
    }

    fn finalized_status() -> Value {
        json!({
            "slot": 1,
            "confirmations": null,
            "status": {"Ok": null},
            "err": null,
            "confirmationStatus": "finalized"
        })
    }

    fn confirmed_status() -> Value {
        json!({
            "slot": 1,
            "confirmations": 5,
            "status": {"Ok": null},
            "err": null,
            "confirmationStatus": "confirmed"
        })
    }

    fn failed_status() -> Value {
        json!({
            "slot": 1,
            "confirmations": null,
            "status": {"Err": "BlockhashNotFound"},
            "err": "BlockhashNotFound",
            "confirmationStatus": "finalized"
        })
    }

    fn statuses_response(statuses: Vec<Value>) -> Value {
        json!({
            "context": {"apiVersion": "1.18.0", "slot": 1},
            "value": statuses
        })
    }

    fn latest_blockhash_response(last_valid_block_height: u64) -> Value {
        json!({
            "context": {"apiVersion": "1.18.0", "slot": 1},
            "value": {
                "blockhash": Hash::new_unique().to_string(),
                "lastValidBlockHeight": last_valid_block_height
            }
        })
    }

    #[tokio::test]
    async fn refresh_empty_queue() {
        let mock_server = MockServer::start().await;
        let mut db = Db::default();
        db.expect_get_transactions()
            .times(1)
            .return_once(|_| Ok(vec![]));
        db.expect_update_transactions().never();

        let payer = Arc::new(Keypair::new());
        let manager = make_manager(db, mock_server.uri(), payer, 0);

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_pending_blockhash_valid() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![Value::Null]),
        )
        .await;

        let signature = unique_signature();
        let payer = Arc::new(Keypair::new());
        let payer_pubkey = payer.pubkey();
        let body = dummy_tx_body(payer_pubkey);

        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature,
                body,
                last_valid_block_height: 200,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions().never();

        let manager = make_manager(db, mock_server.uri(), payer, 9999);
        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_pending_blockhash_expired_resigns() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(500)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![Value::Null]),
        )
        .await;
        mock_solana_method(
            &mock_server,
            "getLatestBlockhash",
            latest_blockhash_response(800),
        )
        .await;
        mock_send_transaction_echo(&mock_server).await;

        let old_signature = unique_signature();
        let payer = Arc::new(Keypair::new());
        let payer_pubkey = payer.pubkey();
        let body = dummy_tx_body(payer_pubkey);

        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature: old_signature,
                body,
                last_valid_block_height: 100,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable, updated| {
                assert!(deletable.is_empty());
                let updated = updated.as_ref().unwrap();
                assert_eq!(updated.old_signature, old_signature);
                assert_ne!(updated.new_signature, old_signature);
                assert_eq!(updated.new_last_valid_block_height, 800);
                true
            })
            .return_once(|_, _, _| Ok(()));

        let manager = make_manager(db, mock_server.uri(), payer, 0);
        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_finalized_marks_deletable() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![finalized_status()]),
        )
        .await;

        let signature = unique_signature();
        let payer = Arc::new(Keypair::new());
        let body = dummy_tx_body(payer.pubkey());

        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature,
                body,
                last_valid_block_height: 200,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable, updated| {
                assert!(updated.is_none());
                assert_eq!(deletable.len(), 1);
                assert_eq!(deletable[0], signature);
                true
            })
            .return_once(|_, _, _| Ok(()));

        let manager = make_manager(db, mock_server.uri(), payer, 0);
        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_confirmed_not_finalized_waits() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![confirmed_status()]),
        )
        .await;

        let payer = Arc::new(Keypair::new());
        let body = dummy_tx_body(payer.pubkey());
        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature: unique_signature(),
                body,
                last_valid_block_height: 200,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions().never();

        let manager = make_manager(db, mock_server.uri(), payer, 0);
        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_failed_marks_deletable() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![failed_status()]),
        )
        .await;

        let signature = unique_signature();
        let payer = Arc::new(Keypair::new());
        let body = dummy_tx_body(payer.pubkey());

        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature,
                body,
                last_valid_block_height: 200,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable, updated| {
                assert!(updated.is_none());
                assert_eq!(deletable.len(), 1);
                assert_eq!(deletable[0], signature);
                true
            })
            .return_once(|_, _, _| Ok(()));

        let manager = make_manager(db, mock_server.uri(), payer, 0);
        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn refresh_get_signature_statuses_rpc_failure() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_failure(&mock_server, "getSignatureStatuses", "boom").await;

        let payer = Arc::new(Keypair::new());
        let body = dummy_tx_body(payer.pubkey());
        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature: unique_signature(),
                body,
                last_valid_block_height: 200,
                broadcasted_at: Utc::now().naive_utc(),
            }])
        });
        db.expect_update_transactions().never();

        let manager = make_manager(db, mock_server.uri(), payer, 0);
        assert!(manager.refresh_transactions().await.is_err());
    }

    #[tokio::test]
    async fn refresh_resubmission_time_passed_resigns_when_status_null() {
        let mock_server = MockServer::start().await;
        mock_solana_method(&mock_server, "getBlockHeight", json!(50)).await;
        mock_solana_method(
            &mock_server,
            "getSignatureStatuses",
            statuses_response(vec![Value::Null]),
        )
        .await;
        mock_solana_method(
            &mock_server,
            "getLatestBlockhash",
            latest_blockhash_response(900),
        )
        .await;
        mock_send_transaction_echo(&mock_server).await;

        let old_signature = unique_signature();
        let payer = Arc::new(Keypair::new());
        let body = dummy_tx_body(payer.pubkey());

        let mut db = Db::default();
        db.expect_get_transactions().times(1).return_once(move |_| {
            Ok(vec![Transaction {
                signature: old_signature,
                body,
                last_valid_block_height: 999,
                broadcasted_at: Utc::now().naive_utc() - Duration::seconds(120),
            }])
        });
        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable, updated| {
                assert!(deletable.is_empty());
                let updated = updated.as_ref().unwrap();
                assert_eq!(updated.old_signature, old_signature);
                assert_ne!(updated.new_signature, old_signature);
                true
            })
            .return_once(|_, _, _| Ok(()));

        let manager = make_manager(db, mock_server.uri(), payer, 60);
        manager.refresh_transactions().await.unwrap();
    }
}
