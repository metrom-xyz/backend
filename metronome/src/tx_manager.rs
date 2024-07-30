use std::sync::Arc;

use chrono::Utc;
use ethers::{
    middleware::{signer::SignerMiddlewareError, Middleware},
    providers::{JsonRpcClient, Provider},
    signers::LocalWallet,
    types::{transaction::eip2718::TypedTransaction, U64},
};
use futures::FutureExt;
use metrom_commons::{
    cron_scheduler::{CronScheduler, StartTaskError, TaskError},
    types::{Bytes32, Transaction, Tx},
};
use thiserror::Error;
use tokio::{sync::Mutex, task::JoinHandle};

use crate::{
    contract::metrom::{DistributeRewardsBundle, SetMinimumRewardTokenRateBundle},
    db::{ReadDbError, UpdatedTransaction, WriteDbError},
    types::{MetromContract, MetromSigner},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum RefreshTransactionsError<C: JsonRpcClient + 'static> {
    #[error("Could not fetch currently active transactions from database")]
    GetTransactions(#[source] ReadDbError),
    #[error("Could not fetch current block number")]
    GetCurrentBlockNumber(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("No gas price available on transaction {0}")]
    NoGasPrice(Bytes32),
    #[error("Could not sign transaction with bumped gas price")]
    SignTransaction(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not broadcast transaction with bumped gas price")]
    SendTransaction(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not update the database")]
    UpdateDb(#[source] WriteDbError),
}

#[derive(Error, Debug)]
pub enum SendTransactionsError<C: JsonRpcClient + 'static> {
    #[error("Could not get max nonce from the database")]
    GetDatabaseNonce(#[source] ReadDbError),
    #[error("Could not current nonce from the blockchain")]
    GetOnChainNonce(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not convert on-chain nonce from u256 to i32: {0}")]
    ConvertOnChainNonce(String),
    #[error("Could not fill transaction")]
    FillTransaction(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not sign transaction")]
    SignTransaction(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not broadcast transaction")]
    SendTransaction(#[source] SignerMiddlewareError<Arc<Provider<C>>, LocalWallet>),
    #[error("Could not insert new transactions to database: ADDRESS IMMEDIATELY")]
    Database(#[source] WriteDbError),
}

pub struct TxManager<C: JsonRpcClient + 'static> {
    state_lock: Arc<Mutex<()>>,
    db: Db,
    updater_client: MetromSigner<C>,
    metrom_contract: Arc<MetromContract<C>>,
    max_campaign_updates_per_tx: usize,
    min_resubmission_time_seconds: i64,
    min_confirmations: u64,
}

impl<C: JsonRpcClient + 'static> TxManager<C> {
    pub fn new(
        db: Db,
        updater_client: MetromSigner<C>,
        metrom_contract: Arc<MetromContract<C>>,
        max_campaign_updates_per_tx: usize,
        min_resubmission_time_seconds: i64,
        min_confirmations: u64,
    ) -> Self {
        Self {
            state_lock: Arc::new(Mutex::new(())),
            db,
            updater_client,
            metrom_contract,
            max_campaign_updates_per_tx,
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
                if let Err(err) = this.refresh_transactions().await {
                    tracing::error!("Could not refresh transactions state: {err:?}");
                }
            }
            .boxed()
        })
    }

    #[tracing::instrument(skip_all)]
    async fn refresh_transactions(&self) -> Result<(), RefreshTransactionsError<C>> {
        let current_block_number = self
            .updater_client
            .get_block_number()
            .await
            .map_err(RefreshTransactionsError::GetCurrentBlockNumber)?;

        let transactions = self
            .db
            .get_transactions_sorted_by_nonce()
            .await
            .map_err(RefreshTransactionsError::GetTransactions)?;

        if transactions.is_empty() {
            tracing::info!("No currently active transaction, skipping refresh");
            return Ok(());
        }

        let now = Utc::now().naive_utc();
        let mut deletable_transaction_hashes = vec![];
        let mut updated_transaction = None;

        for transaction in transactions.into_iter() {
            let receipt = match self
                .updater_client
                .provider()
                .get_transaction_receipt(transaction.hash)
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
                    if (current_block_number - confirmation_block_number).as_u64()
                        < self.min_confirmations
                    {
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

                if let Some(status) = receipt.status {
                    if status == U64::zero() {
                        tracing::error!(
                            "Tx with hash {} failed on-chain, not resumbitting",
                            transaction.hash,
                        );
                    } else {
                        tracing::info!(
                            "Tx with hash {} got successfully confirmed on-chain",
                            transaction.hash
                        );
                    }
                } else {
                    tracing::error!(
                        "Could not get status field from receipt of confirmed tx with hash {}, not resubmitting",
                        transaction.hash,
                    );
                }

                deletable_transaction_hashes.push(transaction.hash);
            } else if (now - transaction.broadcasted_at).num_seconds()
                >= self.min_resubmission_time_seconds
            {
                let mut raw_tx: TypedTransaction = transaction.body.0.into();

                let previous_gas_price = raw_tx
                    .gas_price()
                    .ok_or(RefreshTransactionsError::NoGasPrice(transaction.hash))?;
                let bumped_gas_price = previous_gas_price * 11250 / 10000;
                raw_tx.set_gas_price(bumped_gas_price);
                tracing::info!(
                    "Replacing tx with hash {} with bumped gas price tx (from {} to {})",
                    transaction.hash,
                    previous_gas_price,
                    bumped_gas_price
                );

                let tx_signature = self
                    .updater_client
                    .sign_transaction(&raw_tx, self.updater_client.address())
                    .await
                    .map_err(RefreshTransactionsError::SignTransaction)?;

                match self
                    .updater_client
                    .send_raw_transaction(raw_tx.rlp_signed(&tx_signature))
                    .await
                {
                    Ok(tx) => {
                        let new_hash: Bytes32 = tx.tx_hash().into();
                        tracing::info!(
                            "Replacement tx with hash {} successfully submitted",
                            new_hash
                        );
                        updated_transaction = Some(UpdatedTransaction {
                            old_hash: transaction.hash,
                            new_hash,
                            new_body: Tx(raw_tx.into()),
                            broadcasted_at: Utc::now().naive_utc(),
                        });
                        break;
                    }
                    Err(err) => {
                        if err.to_string().contains("nonce too low") {
                            tracing::warn!(
                                "Got nonce too low error while replacing tx with hash {}: not resubmitting",
                                transaction.hash
                            );
                            // "nonce too low" errors may happen if we try to broadcast a higher
                            // gas price tx and meanwhile the replacement tx got mined
                            deletable_transaction_hashes.push(transaction.hash);
                            continue;
                        } else {
                            return Err(RefreshTransactionsError::SendTransaction(err));
                        }
                    }
                };
            } else {
                tracing::info!(
                    "Not enough time passed in order to resubmit the first non-confirmed tx"
                );
                break;
            }
        }

        if !deletable_transaction_hashes.is_empty() || updated_transaction.is_some() {
            self.db
                .update_transactions(deletable_transaction_hashes, updated_transaction)
                .await
                .map_err(RefreshTransactionsError::UpdateDb)?;
        }

        Ok(())
    }

    async fn send_transactions(
        &self,
        raw_transactions: Vec<TypedTransaction>,
    ) -> Result<(), SendTransactionsError<C>> {
        let _lock = self.state_lock.lock().await;

        let mut nonce: i32 = if let Some(nonce) = self
            .db
            .get_max_transactions_nonce()
            .await
            .map_err(SendTransactionsError::GetDatabaseNonce)?
        {
            nonce + 1
        } else {
            let nonce = self
                .updater_client
                .get_transaction_count(self.updater_client.address(), None)
                .await
                .map_err(SendTransactionsError::GetOnChainNonce)?;
            i32::try_from(nonce)
                .map_err(|err| SendTransactionsError::ConvertOnChainNonce(err.into()))?
        };

        for mut raw_transaction in raw_transactions.into_iter() {
            raw_transaction.set_nonce(nonce);

            self.updater_client
                .fill_transaction(&mut raw_transaction, None)
                .await
                .map_err(SendTransactionsError::FillTransaction)?;

            let tx_signature = self
                .updater_client
                .sign_transaction(&raw_transaction, self.updater_client.address())
                .await
                .map_err(SendTransactionsError::SignTransaction)?;

            let sent_tx = self
                .updater_client
                .send_raw_transaction(raw_transaction.rlp_signed(&tx_signature))
                .await
                .map_err(SendTransactionsError::SendTransaction)?;

            self.db
                .insert_transaction(Transaction {
                    hash: Bytes32(sent_tx.tx_hash().0),
                    nonce,
                    body: Tx(raw_transaction.into()),
                    broadcasted_at: Utc::now().naive_utc(),
                })
                .await
                .map_err(SendTransactionsError::Database)?;

            nonce += 1;
            tracing::info!("Tx with hash 0x{:x} acknowledged", sent_tx.tx_hash());
        }

        Ok(())
    }

    pub async fn update_campaigns(
        &self,
        updates: Vec<DistributeRewardsBundle>,
    ) -> Result<(), SendTransactionsError<C>> {
        self.send_transactions(
            updates
                .chunks(self.max_campaign_updates_per_tx)
                .map(|chunk| self.metrom_contract.distribute_rewards(chunk.to_vec()).tx)
                .collect(),
        )
        .await
    }

    pub async fn update_whitelisted_reward_token_rates(
        &self,
        updates: Vec<SetMinimumRewardTokenRateBundle>,
    ) -> Result<(), SendTransactionsError<C>> {
        self.send_transactions(vec![
            self.metrom_contract
                .set_minimum_reward_token_rates(updates)
                .tx,
        ])
        .await
    }
}

#[cfg(test)]
mod test {
    use ethers::{
        middleware::SignerMiddleware,
        providers::{JsonRpcError, MockProvider, MockResponse},
        types::{Block, FeeHistory, TransactionReceipt, TransactionRequest, H256, U256},
        utils::hex::ToHexExt,
    };
    use metrom_commons::types::Address;

    use crate::contract::Metrom;

    use super::*;

    fn get_signer(mocked_provider: Arc<Provider<MockProvider>>) -> MetromSigner<MockProvider> {
        H256::random()
            .encode_hex()
            .parse::<LocalWallet>()
            .map(|wallet| SignerMiddleware::new(mocked_provider.clone(), wallet))
            .unwrap()
    }

    #[tokio::test]
    async fn test_refresh_transactions_nothing_in_queue() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // get block number
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::one()).unwrap(),
        ));

        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(|| Ok(vec![]));

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_fails_get_block_number() {
        let db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        let json_rpc_error = JsonRpcError {
            code: 100010101010,
            message: "Test purposes".into(),
            data: None,
        };
        client.push_response(MockResponse::Error(json_rpc_error.clone()));

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            0,
        );

        assert!(manager.refresh_transactions().await.is_err_and(|err| {
            match err {
                RefreshTransactionsError::GetCurrentBlockNumber(_) => true,
                _ => false,
            }
        }));
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_fails_get_receipt() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // get receipt
        let json_rpc_error = JsonRpcError {
            code: 100010101010,
            message: "Test purposes".into(),
            data: None,
        };
        client.push_response(MockResponse::Error(json_rpc_error.clone()));

        // get block number
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::one()).unwrap(),
        ));

        let tx_hash = Bytes32(H256::random().0);
        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
                Ok(vec![Transaction {
                    hash: tx_hash.clone(),
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions().never();

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_2_in_queue_second_fails_get_receipt() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // second get receipt fails
        let json_rpc_error = JsonRpcError {
            code: 10001,
            message: "Test purposes".into(),
            data: None,
        };
        client.push_response(MockResponse::Error(json_rpc_error.clone()));

        // first get receipt succeeds and marks the tx as confirmed on-chain
        let tx_hash = Bytes32(H256::random().0);
        client.push_response(MockResponse::Value(
            serde_json::to_value(&TransactionReceipt {
                transaction_hash: H256(tx_hash.0),
                status: Some(U64::one()),
                block_number: Some(U64::zero()),
                ..Default::default()
            })
            .unwrap(),
        ));

        // get block number
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::from_dec_str("10").unwrap()).unwrap(),
        ));

        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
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
                        hash: Bytes32(H256::random().0),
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
            .withf(move |deletable_hashes, updated| {
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), tx_hash);
                assert!(updated.is_none());
                true
            })
            .return_once(move |_, _| Ok(()));

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            10,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_1_in_queue_confirmed_not_enough_confirmations() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());
        let min_confirmations = 10;

        // get receipt succeeds and marks the tx as confirmed on-chain at block 1
        client.push_response(MockResponse::Value(
            serde_json::to_value(&TransactionReceipt {
                status: Some(U64::one()),
                block_number: Some(U64::zero()),
                ..Default::default()
            })
            .unwrap(),
        ));

        // get block number (it will return 0)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::one()).unwrap(),
        ));

        let tx_hash = Bytes32(H256::random().0);
        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
                Ok(vec![Transaction {
                    hash: tx_hash.clone(),
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });
        db.expect_update_transactions().never();

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            min_confirmations,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_1_in_queue_confirmed_enough_confirmations() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());
        let min_confirmations = 10;

        // get receipt succeeds and marks the tx as confirmed on-chain at block 1
        client.push_response(MockResponse::Value(
            serde_json::to_value(&TransactionReceipt {
                status: Some(U64::one()),
                block_number: Some(U64::zero()),
                ..Default::default()
            })
            .unwrap(),
        ));

        // get block number (it will return 0)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::from_dec_str("10").unwrap()).unwrap(),
        ));

        let tx_hash = Bytes32(H256::random().0);
        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
                Ok(vec![Transaction {
                    hash: tx_hash.clone(),
                    nonce: 1,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions()
            .times(1)
            .withf(move |deletable_hashes, updated| {
                assert!(updated.is_none());
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), tx_hash);
                true
            })
            .return_once(move |_, _| Ok(()));

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            min_confirmations,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_2_in_queue_one_confirmed() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // mock the the bumped gas price tx send (by returning its hash)
        let bumped_second_tx_hash = Bytes32(H256::random().0);
        client.push_response(MockResponse::Value(
            serde_json::to_value(&bumped_second_tx_hash.clone()).unwrap(),
        ));

        // second get receipt succeeds but returns none (tx not confirmed scenario)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&None::<()>).unwrap(),
        ));

        // first get receipt succeeds and marks the tx as confirmed on-chain (whether it failed or not)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&TransactionReceipt {
                block_number: Some(U64::zero()),
                ..Default::default()
            })
            .unwrap(),
        ));

        // get block number (it will return 1)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::one()).unwrap(),
        ));

        let first_hash = Bytes32(H256::random().0);
        let second_hash = Bytes32(H256::random().0);
        let second_initial_gas_price = U256::from_dec_str("1000000000").unwrap();
        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
                Ok(vec![
                    Transaction {
                        hash: first_hash.clone(),
                        nonce: 0,
                        body: Tx(TransactionRequest {
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: second_hash.clone(),
                        nonce: 1,
                        body: Tx(TransactionRequest {
                            gas_price: Some(second_initial_gas_price),
                            ..Default::default()
                        }),
                        broadcasted_at: Utc::now().naive_utc(),
                    },
                    Transaction {
                        hash: Bytes32(H256::random().0),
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
            .withf(move |deletable_hashes, updated| {
                assert_eq!(deletable_hashes.len(), 1);
                assert_eq!(*deletable_hashes.first().unwrap(), first_hash);
                let updated = updated.as_ref().unwrap();
                assert_eq!(updated.old_hash, second_hash);
                assert_eq!(updated.new_hash, bumped_second_tx_hash);
                assert_eq!(
                    updated.new_body.gas_price.unwrap(),
                    U256::from_dec_str("1125000000").unwrap()
                );
                true
            })
            .return_once(move |_, _| Ok(()));

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            0,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_refresh_transactions_one_in_queue_not_enough_time_passed() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // get receipt succeeds but returns none (tx not confirmed scenario)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&None::<()>).unwrap(),
        ));

        // get block number (it will return 10)
        client.push_response(MockResponse::Value(
            serde_json::to_value(&U64::zero()).unwrap(),
        ));

        let first_hash = Bytes32(H256::random().0);
        db.expect_get_transactions_sorted_by_nonce()
            .times(1)
            .return_once(move || {
                Ok(vec![Transaction {
                    hash: first_hash.clone(),
                    nonce: 0,
                    body: Tx(TransactionRequest {
                        ..Default::default()
                    }),
                    broadcasted_at: Utc::now().naive_utc(),
                }])
            });

        db.expect_update_transactions().never();

        let manager = TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            100000,
            0,
        );

        manager.refresh_transactions().await.unwrap();
    }

    #[tokio::test]
    async fn test_send_transactions_single_no_previous() {
        let mut db = Db::default();
        let (provider, client) = Provider::mocked();
        let provider = Arc::new(provider);
        let metrom_contract = Metrom::new(Address::random().0, provider.clone());

        // mock the tx send by returning its hash
        let sent_tx_hash = Bytes32(H256::random().0);
        client.push_response(MockResponse::Value(
            serde_json::to_value(&sent_tx_hash.clone()).unwrap(),
        ));

        // mock the estimate gas call
        let sent_tx_gas = U256::from_dec_str("100000").unwrap();
        client.push_response(MockResponse::Value(
            serde_json::to_value(&sent_tx_gas.clone()).unwrap(),
        ));

        // mock the fee history call that is issued in order to set the fees
        client.push_response(MockResponse::Value(
            serde_json::to_value(&FeeHistory {
                base_fee_per_gas: vec![],
                gas_used_ratio: vec![],
                oldest_block: U256::from_dec_str("1").unwrap(),
                reward: vec![],
            })
            .unwrap(),
        ));

        // mock the get block call that is issued in order to set the fees
        let mut block = Block::<H256>::default();
        block.base_fee_per_gas = Some(U256::from_dec_str("10000000").unwrap());
        client.push_response(MockResponse::Value(
            serde_json::to_value(&block.clone()).unwrap(),
        ));

        db.expect_get_max_transactions_nonce()
            .times(1)
            .return_once(move || Ok(Some(2i32)));

        db.expect_insert_transaction()
            .times(1)
            .withf(move |tx| {
                assert_eq!(tx.hash, sent_tx_hash);
                assert_eq!(tx.nonce, 3);
                assert_eq!(tx.body.nonce, Some(U256::from_dec_str("3").unwrap()));
                assert_eq!(tx.body.gas, Some(sent_tx_gas));
                true
            })
            .return_once(move |_| Ok(()));

        TxManager::new(
            db,
            get_signer(provider.clone()),
            Arc::new(metrom_contract),
            1,
            100000,
            0,
        )
        .send_transactions(vec![TypedTransaction::default()])
        .await
        .unwrap();
    }

    // #[tokio::test]
    // async fn test_send_transactions_single_no_previous_with_min_confirmations() {
    //     let mut db = Db::default();
    //     let (provider, client) = Provider::mocked();
    //     let provider = Arc::new(provider);
    //     let metrom_contract = Metrom::new(Address::random().0, provider.clone());

    //     // mock the tx send by returning its hash
    //     let sent_tx_hash = Bytes32(H256::random().0);
    //     client.push_response(MockResponse::Value(
    //         serde_json::to_value(&sent_tx_hash.clone()).unwrap(),
    //     ));

    //     // mock the estimate gas call
    //     let sent_tx_gas = U256::from_dec_str("100000").unwrap();
    //     client.push_response(MockResponse::Value(
    //         serde_json::to_value(&sent_tx_gas.clone()).unwrap(),
    //     ));

    //     // mock the fee history call that is issued in order to set the fees
    //     client.push_response(MockResponse::Value(
    //         serde_json::to_value(&FeeHistory {
    //             base_fee_per_gas: vec![],
    //             gas_used_ratio: vec![],
    //             oldest_block: U256::from_dec_str("1").unwrap(),
    //             reward: vec![],
    //         })
    //         .unwrap(),
    //     ));

    //     // mock the get block call that is issued in order to set the fees
    //     let mut block = Block::<H256>::default();
    //     block.base_fee_per_gas = Some(U256::from_dec_str("10000000").unwrap());
    //     client.push_response(MockResponse::Value(
    //         serde_json::to_value(&block.clone()).unwrap(),
    //     ));

    //     db.expect_get_max_transactions_nonce()
    //         .times(1)
    //         .return_once(move || Ok(Some(2i32)));

    //     db.expect_insert_transaction()
    //         .times(1)
    //         .withf(move |tx| {
    //             assert_eq!(tx.hash, sent_tx_hash);
    //             assert_eq!(tx.nonce, 3);
    //             assert_eq!(tx.body.nonce, Some(U256::from_dec_str("3").unwrap()));
    //             assert_eq!(tx.body.gas, Some(sent_tx_gas));
    //             true
    //         })
    //         .return_once(move |_| Ok(()));

    //     TxManager::new(
    //         db,
    //         get_signer(provider.clone()),
    //         Arc::new(metrom_contract),
    //         1,
    //         100000,
    //         0,
    //     )
    //     .send_transactions(vec![TypedTransaction::default()])
    //     .await
    //     .unwrap();
    // }
}
