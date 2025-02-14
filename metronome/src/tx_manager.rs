use std::sync::Arc;

use alloy::{
    network::{
        Ethereum, EthereumWallet, NetworkWallet, TransactionBuilder, TransactionBuilderError,
    },
    primitives::B256,
    providers::Provider,
    rpc::types::TransactionRequest,
    transports::{RpcError, TransportErrorKind},
};
use chrono::Utc;
use futures::FutureExt;
use metrom_commons::{
    contracts::{
        Metrom::{DistributeRewardsBundle, SetMinimumTokenRateBundle},
        MetromClient,
    },
    cron_scheduler::{CronScheduler, StartTaskError, TaskError},
    types::tx::Tx,
};
use thiserror::Error;
use tokio::{sync::Mutex, task::JoinHandle};
use tracing::Instrument;

use crate::{
    db::{transactions::UpdateTransactionsError, ReadDbError, WriteDbError},
    types::{
        transactions::{Transaction, UpdatedTransaction},
        MetromUpdaterProvider,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum RefreshTransactionsError {
    #[error("Could not fetch current block number")]
    GetCurrentBlockNumber(#[source] RpcError<TransportErrorKind>),
    #[error("Could not fetch currently active transactions from database")]
    GetTransactions(#[source] ReadDbError),
    #[error("Could not update the database")]
    UpdateDb(#[source] UpdateTransactionsError),
}

#[derive(Error, Debug)]
pub enum SendTransactionsError {
    #[error("Could not get max nonce from the database")]
    GetDatabaseNonce(#[source] ReadDbError),
    #[error("Could not current nonce from the blockchain")]
    GetOnChainNonce(#[source] RpcError<TransportErrorKind>),
    #[error("Could not estimate gas")]
    EstimateGas(#[source] RpcError<TransportErrorKind>),
    #[error("Could not get gas price")]
    GetGasPrice(#[source] RpcError<TransportErrorKind>),
    #[error("Could not estimate EIP 1559 fees")]
    EstimateEip1559Fees(#[source] RpcError<TransportErrorKind>),
    #[error("Could not fill transaction")]
    FillTransaction(#[source] RpcError<TransportErrorKind>),
    #[error("Could not convert filled transaction to builder")]
    NoBuilder,
    #[error("Could not sign transaction")]
    SignTransaction(#[source] TransactionBuilderError<Ethereum>),
    #[error("Could not broadcast transaction")]
    SendTransaction(#[source] RpcError<TransportErrorKind>),
    #[error("Could not insert new transactions to database: ADDRESS IMMEDIATELY")]
    UpdateDb(#[source] WriteDbError),
}

pub struct TransactionsManager {
    state_lock: Arc<Mutex<()>>,
    chain_id: i32,
    db: Arc<Db>,
    updater_provider: MetromUpdaterProvider,
    updater_wallet: EthereumWallet,
    metrom_contract: Arc<MetromClient>,
    force_legacy: bool,
    max_campaign_updates_per_transaction: usize,
    min_resubmission_time_seconds: i64,
    min_confirmations: u64,
}

impl TransactionsManager {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        updater_provider: MetromUpdaterProvider,
        updater_wallet: EthereumWallet,
        metrom_contract: Arc<MetromClient>,
        force_legacy: bool,
        max_campaign_updates_per_transaction: usize,
        min_resubmission_time_seconds: i64,
        min_confirmations: u64,
    ) -> Self {
        Self {
            state_lock: Arc::new(Mutex::new(())),
            chain_id,
            db,
            updater_provider,
            updater_wallet,
            metrom_contract,
            force_legacy,
            max_campaign_updates_per_transaction,
            min_resubmission_time_seconds,
            min_confirmations,
        }
    }

    pub fn start_background_checker(
        self: Arc<Self>,
        schedule: String,
    ) -> Result<JoinHandle<Result<(), TaskError>>, StartTaskError> {
        CronScheduler::start(schedule, (), move |_, _| {
            let this = self.clone();
            async move {
                if let Err(err) = this.refresh_transactions().in_current_span().await {
                    tracing::error!("Could not refresh transactions state: {err:?}");
                }
            }
            .in_current_span()
            .boxed()
        })
    }

    async fn refresh_transactions(&self) -> Result<(), RefreshTransactionsError> {
        let current_block_number = self
            .updater_provider
            .get_block_number()
            .in_current_span()
            .await
            .map_err(RefreshTransactionsError::GetCurrentBlockNumber)?;

        let transactions = self
            .db
            .get_transactions_sorted_by_nonce_asc(self.chain_id)
            .in_current_span()
            .await
            .map_err(RefreshTransactionsError::GetTransactions)?;

        if transactions.is_empty() {
            tracing::info!("No currently active transaction, skipping refresh");
            return Ok(());
        }

        let mut deletable_transaction_hashes = vec![];
        let mut updated_transaction = None;

        for transaction in transactions.into_iter() {
            let receipt = match self
                .updater_provider
                .get_transaction_receipt(transaction.hash)
                .in_current_span()
                .await
            {
                Ok(receipt) => receipt,
                Err(err) => {
                    tracing::error!(
                        "Could not fetch receipt for transaction with hash {}: {:?}",
                        transaction.hash,
                        err
                    );
                    break;
                }
            };

            if let Some(receipt) = receipt {
                if let Some(confirmation_block_number) = receipt.block_number {
                    if current_block_number - confirmation_block_number < self.min_confirmations {
                        tracing::info!(
                            "Not enough confirmations for transaction with hash {}",
                            transaction.hash
                        );
                        break;
                    }
                } else {
                    tracing::error!(
                        "No confirmation block number field in transaction with hash {}",
                        transaction.hash
                    );
                    break;
                }

                if receipt.status() {
                    tracing::info!(
                        "Transaction with hash {} got successfully confirmed on-chain",
                        transaction.hash
                    );
                } else {
                    tracing::error!(
                        "Transaction with hash {} failed on-chain, not resumbitting",
                        transaction.hash,
                    );
                }

                deletable_transaction_hashes.push(transaction.hash);
            } else if (Utc::now().naive_utc() - transaction.broadcasted_at).num_seconds()
                >= self.min_resubmission_time_seconds
            {
                let mut transaction_request = transaction.body.0;

                if let Some(previous_gas_price) = transaction_request.gas_price {
                    let bumped_gas_price = previous_gas_price * 11250 / 10000;
                    transaction_request.set_gas_price(bumped_gas_price);
                    tracing::info!(
                        "Replacing legacy transaction with hash {} with bumped gas price transaction (from {} to {})",
                        transaction.hash,
                        previous_gas_price,
                        bumped_gas_price
                    );
                } else if let (
                    Some(previous_max_fee_per_gas),
                    Some(previous_max_priority_fee_per_gas),
                ) = (
                    transaction_request.max_fee_per_gas,
                    transaction_request.max_priority_fee_per_gas,
                ) {
                    let bumped_max_fee_per_gas = previous_max_fee_per_gas * 11250 / 10000;
                    let bumped_max_priority_fee_per_gas =
                        previous_max_priority_fee_per_gas * 11250 / 10000;
                    transaction_request.set_max_fee_per_gas(bumped_max_fee_per_gas);
                    transaction_request
                        .set_max_priority_fee_per_gas(bumped_max_priority_fee_per_gas);
                    tracing::info!(
                        "Replacing eip 1559 transaction with hash {} with bumped gas transaction (max fee per gas from {} to {}, max priority fee per gas from {} to {})",
                        transaction.hash,
                        previous_max_fee_per_gas,
                        bumped_max_fee_per_gas,
                        previous_max_priority_fee_per_gas,
                        bumped_max_priority_fee_per_gas
                    );
                } else {
                    tracing::error!(
                        "No gas price or max fee per gas and max priority fee per gas fields available on transaction object with hash {} in chain with id {}, skipping resubmission",
                        transaction.hash,
                        self.chain_id
                    );
                    break;
                };

                let envelope = match transaction_request
                    .clone()
                    .build(&self.updater_wallet)
                    .in_current_span()
                    .await
                {
                    Ok(envelope) => envelope,
                    Err(err) => {
                        tracing::error!(
                            "Could not sign replacement transaction for {}: {:?}",
                            transaction.hash,
                            err
                        );
                        break;
                    }
                };

                match self
                    .updater_provider
                    .send_tx_envelope(envelope)
                    .in_current_span()
                    .await
                {
                    Ok(sent_transaction) => {
                        let new_hash: B256 = *sent_transaction.tx_hash();
                        tracing::info!(
                            "Replacement transaction with hash {} successfully submitted",
                            new_hash
                        );
                        updated_transaction = Some(UpdatedTransaction {
                            old_hash: transaction.hash,
                            new_hash,
                            new_body: Tx(transaction_request),
                            new_broadcasted_at: Utc::now().naive_utc(),
                        });
                        break;
                    }
                    Err(err) => {
                        if let RpcError::ErrorResp(err) = &err {
                            if err.message.contains("nonce too low") {
                                tracing::warn!(
                                    "Got nonce too low error while replacing transaction with hash {}: not resubmitting",
                                    transaction.hash
                                );
                                // "nonce too low" errors may happen if we try to broadcast a higher
                                // gas price transaction and meanwhile the replacement transaction
                                // gets mined
                                deletable_transaction_hashes.push(transaction.hash);
                                continue;
                            }
                        }
                        tracing::error!(
                            "Could not broadcast replacement transaction with bumped gas price for hash {}: {:?}",
                            transaction.hash,
                            err
                        );
                        break;
                    }
                };
            } else {
                tracing::info!(
                    "Not enough time passed in order to resubmit the first non-confirmed transaction"
                );
                break;
            }
        }

        if !deletable_transaction_hashes.is_empty() || updated_transaction.is_some() {
            self.db
                .update_transactions(
                    self.chain_id,
                    deletable_transaction_hashes,
                    updated_transaction,
                )
                .in_current_span()
                .await
                .map_err(RefreshTransactionsError::UpdateDb)?;
        }

        Ok(())
    }

    async fn send_transactions(
        &self,
        transactions: Vec<TransactionRequest>,
    ) -> Result<(), SendTransactionsError> {
        let _lock = self.state_lock.lock().in_current_span().await;

        let mut nonce = if let Some(nonce) = self
            .db
            .get_max_transactions_nonce(self.chain_id)
            .in_current_span()
            .await
            .map_err(SendTransactionsError::GetDatabaseNonce)?
        {
            (nonce + 1) as u64
        } else {
            self.updater_provider
                .get_transaction_count(NetworkWallet::<Ethereum>::default_signer_address(
                    &self.updater_wallet,
                ))
                .await
                .map_err(SendTransactionsError::GetOnChainNonce)?
        };

        for mut transaction in transactions.into_iter() {
            transaction.set_nonce(nonce);
            transaction.set_from(
                <EthereumWallet as NetworkWallet<Ethereum>>::default_signer_address(
                    &self.updater_wallet,
                ),
            );

            transaction.set_gas_limit(
                self.updater_provider
                    .estimate_gas(&transaction)
                    .await
                    .map_err(SendTransactionsError::EstimateGas)?,
            );

            if self.force_legacy {
                transaction.set_gas_price(
                    self.updater_provider
                        .get_gas_price()
                        .in_current_span()
                        .await
                        .map_err(SendTransactionsError::GetGasPrice)?,
                );
            } else {
                let estimate = self
                    .updater_provider
                    .estimate_eip1559_fees(None)
                    .in_current_span()
                    .await
                    .map_err(SendTransactionsError::EstimateEip1559Fees)?;
                transaction.set_max_fee_per_gas(estimate.max_fee_per_gas);
                transaction.set_max_priority_fee_per_gas(estimate.max_priority_fee_per_gas);
            }

            let filled_transaction = &self
                .updater_provider
                .fill(transaction)
                .in_current_span()
                .await
                .map_err(SendTransactionsError::FillTransaction)?;
            let filled_transaction = filled_transaction
                .as_builder()
                .ok_or(SendTransactionsError::NoBuilder)?;

            let envelope = filled_transaction
                .clone()
                .build(&self.updater_wallet)
                .in_current_span()
                .await
                .map_err(SendTransactionsError::SignTransaction)?;

            let sent_transaction = self
                .updater_provider
                .send_tx_envelope(envelope)
                .in_current_span()
                .await
                .map_err(SendTransactionsError::SendTransaction)?;

            self.db
                .insert_transaction(
                    self.chain_id,
                    Transaction {
                        hash: *sent_transaction.tx_hash(),
                        nonce: nonce as i32,
                        body: Tx(filled_transaction.clone()),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                )
                .in_current_span()
                .await
                .map_err(SendTransactionsError::UpdateDb)?;

            nonce += 1;
            tracing::info!(
                "Transaction with hash 0x{:x} acknowledged",
                sent_transaction.tx_hash()
            );
        }

        Ok(())
    }

    pub async fn update_campaigns(
        &self,
        updates: Vec<DistributeRewardsBundle>,
    ) -> Result<(), SendTransactionsError> {
        self.send_transactions(
            updates
                .chunks(self.max_campaign_updates_per_transaction)
                .map(|chunk| {
                    self.metrom_contract
                        .distributeRewards(chunk.to_vec())
                        .into_transaction_request()
                })
                .collect(),
        )
        .in_current_span()
        .await
    }

    pub async fn update_token_rates(
        &self,
        reward_token_updates: Vec<SetMinimumTokenRateBundle>,
        fee_token_updates: Vec<SetMinimumTokenRateBundle>,
    ) -> Result<(), SendTransactionsError> {
        self.send_transactions(vec![self
            .metrom_contract
            .setMinimumTokenRates(reward_token_updates, fee_token_updates)
            .into_transaction_request()])
            .in_current_span()
            .await
    }
}

#[cfg(test)]
mod test {
    use alloy::{
        primitives::{Address, TxKind, B256},
        providers::{fillers::ChainIdFiller, ProviderBuilder},
        rpc::types::{Block, FeeHistory, Header},
        signers::local::PrivateKeySigner,
    };
    use metrom_commons::{
        clients::{get_retryable_http_rpc_client, RetryableReqwestProvider},
        contracts::Metrom,
    };
    use wiremock::MockServer;

    use super::*;

    mod jrpc {
        use alloy::{
            consensus::{Eip658Value, Receipt, ReceiptEnvelope, ReceiptWithBloom},
            primitives::{Address, TxHash},
            rpc::types::TransactionReceipt,
        };
        use serde::Serialize;
        use serde_json::json;
        use wiremock::{
            matchers::{body_partial_json, method, path},
            Mock, MockServer, ResponseTemplate,
        };

        pub async fn mock_success<'a, J: Serialize>(
            mock_server: &MockServer,
            rpc_method: &'a str,
            result: J,
        ) {
            mock_inner(
                mock_server,
                rpc_method,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1000,
                    "result": result
                }),
            )
            .await;
        }

        pub async fn mock_failure<'a>(
            mock_server: &MockServer,
            rpc_method: &'a str,
            message: &'a str,
        ) {
            mock_inner(
                mock_server,
                rpc_method,
                json!({
                    "jsonrpc": "2.0",
                    "id": 1000,
                    "error": {
                        "code": -3000,
                        "message": message
                    }
                }),
            )
            .await;
        }

        async fn mock_inner<'a>(
            mock_server: &MockServer,
            rpc_method: &'a str,
            response: serde_json::Value,
        ) {
            Mock::given(method("POST"))
                .and(path("/"))
                .and(body_partial_json(json!({ "method": rpc_method })))
                .respond_with(ResponseTemplate::new(200).set_body_json(response))
                .up_to_n_times(1)
                .mount(mock_server)
                .await;
        }

        pub fn mocked_receipt(status: bool, block_number: u64) -> TransactionReceipt {
            TransactionReceipt {
                inner: ReceiptEnvelope::Legacy(ReceiptWithBloom {
                    receipt: Receipt {
                        status: Eip658Value::Eip658(status),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
                transaction_hash: TxHash::random(),
                block_number: Some(block_number),
                transaction_index: None,
                authorization_list: None,
                blob_gas_price: None,
                blob_gas_used: None,
                block_hash: None,
                contract_address: None,
                to: None,
                effective_gas_price: 0,
                gas_used: 0,
                from: Address::ZERO,
            }
        }
    }

    fn get_providers_and_signer(
        mock_server: &MockServer,
    ) -> (
        RetryableReqwestProvider,
        MetromUpdaterProvider,
        EthereumWallet,
    ) {
        let rpc_client = get_retryable_http_rpc_client(mock_server.uri()).unwrap();
        let provider = ProviderBuilder::new().on_client(rpc_client);

        let rpc_client = get_retryable_http_rpc_client(mock_server.uri()).unwrap();
        let updater_provider = ProviderBuilder::new()
            .filler(ChainIdFiller::new(Some(1)))
            .on_client(rpc_client);

        let updater_wallet = EthereumWallet::new(PrivateKeySigner::random());

        (provider, updater_provider, updater_wallet)
    }

    #[tokio::test]
    async fn test_refresh_transactions_nothing_in_queue() {
        let mut db: Db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);

        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x1").await;

        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(|_| Ok(vec![]));

        let manager = TransactionsManager::new(
            1,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_fails_get_block_number() {
        let db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);

        jrpc::mock_failure(&mock_server, "eth_blockNumber", "Test purposes").await;

        let manager = TransactionsManager::new(
            1,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            0,
        );

        assert!(manager.refresh_transactions().await.is_err_and(|err| {
            matches!(err, RefreshTransactionsError::GetCurrentBlockNumber(_))
        }));
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_fails_get_receipt() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        jrpc::mock_failure(&mock_server, "eth_getTransactionReceipt", "Test purposes").await;

        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x1").await;

        let tx_hash = B256::random();
        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![Transaction {
                    hash: tx_hash,
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions().never();

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_2_in_queue_second_fails_get_receipt() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        jrpc::mock_success(&mock_server, "eth_blockNumber", "0xa").await;

        // first get receipt succeeds and marks the tx as confirmed on-chain
        let mocked_receipt = jrpc::mocked_receipt(true, 0);
        let tx_hash = mocked_receipt.transaction_hash;
        jrpc::mock_success(&mock_server, "eth_getTransactionReceipt", mocked_receipt).await;

        // second get receipt fails
        jrpc::mock_failure(&mock_server, "eth_getTransactionReceipt", "Test purposes").await;

        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![
                    Transaction {
                        hash: tx_hash,
                        nonce: 0,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: B256::random(),
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                ])
            });

        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable_hashes, updated| {
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), tx_hash);
                assert!(updated.is_none());
                true
            })
            .return_once(move |_, _, _| Ok(()));

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            10,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_1_in_queue_confirmed_not_enough_confirmations() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let min_confirmations = 10;
        let chain_id = 1i32;

        // get block number (it will return 1)
        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x1").await;

        // get receipt succeeds and marks the tx as confirmed on-chain at block 0
        jrpc::mock_success(
            &mock_server,
            "eth_getTransactionReceipt",
            jrpc::mocked_receipt(true, 0),
        )
        .await;

        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![Transaction {
                    hash: B256::random(),
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });
        db.expect_update_transactions().never();

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            min_confirmations,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_1_in_queue_confirmed_enough_confirmations() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let min_confirmations = 10;
        let chain_id = 1i32;

        // get block number (it will return 11)
        jrpc::mock_success(&mock_server, "eth_blockNumber", "0xb").await;

        // get receipt succeeds and marks the tx as confirmed on-chain at block 1
        jrpc::mock_success(
            &mock_server,
            "eth_getTransactionReceipt",
            jrpc::mocked_receipt(true, 1),
        )
        .await;

        let tx_hash = B256::random();
        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![Transaction {
                    hash: tx_hash,
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable_hashes, updated| {
                assert!(updated.is_none());
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), tx_hash);
                true
            })
            .return_once(move |_, _, _| Ok(()));

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            min_confirmations,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_2_in_queue_one_confirmed_legacy() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        // get block number (it will return 1)
        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x1").await;

        // first get receipt succeeds and marks the tx as confirmed on-chain (whether it failed or not)
        jrpc::mock_success(
            &mock_server,
            "eth_getTransactionReceipt",
            jrpc::mocked_receipt(true, 0),
        )
        .await;

        // second get receipt succeeds but returns none (tx not confirmed scenario)
        jrpc::mock_success(&mock_server, "eth_getTransactionReceipt", None::<()>).await;

        // mock the bumped gas price tx send (by returning its hash)
        let bumped_second_tx_hash = B256::random();
        jrpc::mock_success(
            &mock_server,
            "eth_sendRawTransaction",
            bumped_second_tx_hash,
        )
        .await;

        let first_hash = B256::random();
        let second_hash = B256::random();
        let second_initial_gas_price = 1000000000u128;
        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![
                    Transaction {
                        hash: first_hash,
                        nonce: 0,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: second_hash,
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            gas_price: Some(second_initial_gas_price),
                            to: Some(TxKind::Call(Address::ZERO)),
                            nonce: Some(1),
                            gas: Some(1000000),
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: B256::random(),
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                ])
            });

        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable_hashes, updated| {
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), first_hash);
                let updated = updated.as_ref().unwrap();
                assert_eq!(updated.old_hash, second_hash);
                assert_eq!(updated.new_hash, bumped_second_tx_hash);
                assert_eq!(updated.new_body.0.gas_price.unwrap(), 1125000000u128);
                true
            })
            .return_once(move |_, _, _| Ok(()));

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            true,
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_2_in_queue_one_confirmed_eip_1559() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        // get block number (it will return 1)
        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x1").await;

        // first get receipt succeeds and marks the tx as confirmed on-chain (whether it failed or not)
        jrpc::mock_success(
            &mock_server,
            "eth_getTransactionReceipt",
            jrpc::mocked_receipt(true, 0),
        )
        .await;

        // second get receipt succeeds but returns none (tx not confirmed scenario)
        jrpc::mock_success(&mock_server, "eth_getTransactionReceipt", None::<()>).await;

        // mock the bumped gas price tx send (by returning its hash)
        let bumped_second_tx_hash = B256::random();
        jrpc::mock_success(
            &mock_server,
            "eth_sendRawTransaction",
            bumped_second_tx_hash,
        )
        .await;

        let first_hash = B256::random();
        let second_hash = B256::random();
        let second_initial_max_fee_per_gas = 1000000000u128;
        let second_initial_max_priority_fee_per_gas = 1100000000u128;
        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![
                    Transaction {
                        hash: first_hash,
                        nonce: 0,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: second_hash,
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            max_fee_per_gas: Some(second_initial_max_fee_per_gas),
                            max_priority_fee_per_gas: Some(second_initial_max_priority_fee_per_gas),
                            to: Some(TxKind::Call(Address::ZERO)),
                            nonce: Some(1),
                            gas: Some(1000000),
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: B256::random(),
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                ])
            });

        db.expect_update_transactions()
            .times(1)
            .withf(move |_, deletable_hashes, updated| {
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), first_hash);
                let updated = updated.as_ref().unwrap();
                assert_eq!(updated.old_hash, second_hash);
                assert_eq!(updated.new_hash, bumped_second_tx_hash);
                assert_eq!(updated.new_body.0.max_fee_per_gas.unwrap(), 1125000000u128);
                assert_eq!(
                    updated.new_body.0.max_priority_fee_per_gas.unwrap(),
                    1237500000u128
                );
                true
            })
            .return_once(move |_, _, _| Ok(()));

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_not_enough_time_passed() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        // get block number (it will return 0)
        jrpc::mock_success(&mock_server, "eth_blockNumber", "0x0").await;

        // get receipt succeeds but returns none (tx not confirmed scenario)
        jrpc::mock_success(&mock_server, "eth_getTransactionReceipt", None::<()>).await;

        let first_hash = B256::random();
        db.expect_get_transactions_sorted_by_nonce_asc()
            .times(1)
            .return_once(move |_| {
                Ok(vec![Transaction {
                    hash: first_hash,
                    nonce: 0,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions().never();

        let manager = TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            100000,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_send_transactions_single_no_previous() {
        let mut db = Db::default();
        let mock_server = MockServer::start().await;
        let (provider, updater_provider, updater_wallet) = get_providers_and_signer(&mock_server);
        let metrom_contract = Metrom::new(Address::random(), provider);
        let chain_id = 1i32;

        // mock the estimate gas call
        let sent_tx_gas = 100000u64;
        jrpc::mock_success(&mock_server, "eth_estimateGas", sent_tx_gas).await;

        // mock the eth_feeHistory call that is issued in order to correctly set the EIP 1559 fees
        jrpc::mock_success(
            &mock_server,
            "eth_feeHistory",
            FeeHistory {
                base_fee_per_gas: vec![10000000],
                oldest_block: 0,
                ..Default::default()
            },
        )
        .await;

        // mock the get latest block call that is issued in order to correctly set the EIP 1559 fees
        jrpc::mock_success(
            &mock_server,
            "eth_getBlockByNumber",
            Block::<(), Header> {
                header: Header {
                    inner: alloy::consensus::Header {
                        base_fee_per_gas: Some(10000000),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await;

        // mock the tx send by returning its hash
        let sent_tx_hash = B256::random();
        jrpc::mock_success(&mock_server, "eth_sendRawTransaction", sent_tx_hash).await;

        db.expect_get_max_transactions_nonce()
            .times(1)
            .return_once(move |_| Ok(Some(2i32)));

        db.expect_insert_transaction()
            .times(1)
            .withf(move |_, tx| {
                assert_eq!(tx.hash, sent_tx_hash);
                assert_eq!(tx.nonce, 3);
                assert_eq!(tx.body.0.nonce, Some(3));
                assert_eq!(tx.body.0.gas, Some(sent_tx_gas));
                true
            })
            .return_once(move |_, _| Ok(()));

        let transaction_request = metrom_contract
            .setMinimumTokenRates(
                vec![SetMinimumTokenRateBundle {
                    token: Address::ZERO,
                    minimumRate: "10000".parse().unwrap(),
                }],
                vec![],
            )
            .into_transaction_request();

        TransactionsManager::new(
            chain_id,
            Arc::new(db),
            updater_provider,
            updater_wallet,
            Arc::new(metrom_contract),
            false,
            1,
            100000,
            0,
        )
        .send_transactions(vec![transaction_request])
        .await
        .unwrap();
    }
}
