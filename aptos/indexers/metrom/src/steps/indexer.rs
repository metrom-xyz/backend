use std::sync::Arc;

use anyhow::Context;
use aptos_indexer_processor_sdk::{
    aptos_protos::transaction::v1::{
        Transaction, transaction::TxnData, transaction_payload::Payload,
    },
    traits::{AsyncRunType, AsyncStep, NamedStep, Processable},
    types::transaction_context::TransactionContext,
    utils::errors::ProcessorError,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, accept_campaign_ownership::handle_accept_campaign_ownership,
        claim_reward::handle_claim_reward, create_points_campaign::handle_create_points_campaign,
        create_rewards_campaign::handle_create_rewards_campaign,
        distribute_reward::handle_distribute_reward, initialize::handle_initialize,
        whitelisted_tokens::handle_set_minimum_token_rate,
    },
};

pub struct MetromIndexer {
    chain_id: i32,
    db: Db,
    chain_adapter_client: Arc<ChainAdapterClient>,
}

impl MetromIndexer {
    pub fn new(chain_id: i32, db: Db, chain_adapter_client: Arc<ChainAdapterClient>) -> Self {
        Self {
            chain_id,
            db,
            chain_adapter_client,
        }
    }

    async fn process_inner(&self, transactions: Vec<Transaction>) -> anyhow::Result<()> {
        for transaction in transactions {
            if let Some(TxnData::User(ref user_transaction_data)) = transaction.txn_data
                && let Payload::EntryFunctionPayload(entry_function_payload) = user_transaction_data
                    .request
                    .as_ref()
                    .context("No request object in transaction")?
                    .payload
                    .as_ref()
                    .context("No payload object in request")?
                    .payload
                    .as_ref()
                    .context("No payload object in payload")?
            {
                for (i, event) in user_transaction_data.events.iter().enumerate() {
                    let event_type = event.type_str.clone();

                    let handler_context = EventHandlerContext {
                        db: self.db.clone(),
                        chain_id: self.chain_id,
                        chain_adapter_client: self.chain_adapter_client.clone(),
                        transaction: &transaction,
                        payload: entry_function_payload,
                        event_index: i,
                        event,
                    };

                    if event_type.contains("metrom::Initialize") {
                        handle_initialize(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process initialize event")?;
                    } else if event_type.contains("metrom::CreateRewardsCampaign") {
                        handle_create_rewards_campaign(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process create rewards campaign event")?;
                    } else if event_type.contains("metrom::CreatePointsCampaign") {
                        handle_create_points_campaign(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process create points campaign event")?;
                    } else if event_type.contains("metrom::SetMinimumRewardTokenRate") {
                        handle_set_minimum_token_rate(handler_context, true)
                            .in_current_span()
                            .await
                            .context("Could not process set minimum reward token rate event")?;
                    } else if event_type.contains("metrom::SetMinimumFeeTokenRate") {
                        handle_set_minimum_token_rate(handler_context, false)
                            .in_current_span()
                            .await
                            .context("Could not process set minimum fee token rate event")?;
                    } else if event_type.contains("metrom::AcceptCampaignOwnership") {
                        handle_accept_campaign_ownership(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process accept campaign ownership event")?;
                    } else if event_type.contains("metrom::ClaimReward") {
                        handle_claim_reward(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process claim reward event")?;
                    } else if event_type.contains("metrom::DistributeReward") {
                        handle_distribute_reward(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process distribute reward event")?;
                    }
                }
            }
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl Processable for MetromIndexer {
    type Input = Vec<Transaction>;
    type Output = ();
    type RunType = AsyncRunType;

    async fn process(
        &mut self,
        transactions: TransactionContext<Vec<Transaction>>,
    ) -> Result<Option<TransactionContext<()>>, ProcessorError> {
        self.process_inner(transactions.data)
            .await
            .map_err(|e| ProcessorError::ProcessError {
                message: format!("Processing transactions failed: {e:#}"),
            })?;
        Ok(Some(TransactionContext {
            data: (), // Stub out data since it's not used in the next step
            metadata: transactions.metadata,
        }))
    }
}

impl AsyncStep for MetromIndexer {}

impl NamedStep for MetromIndexer {
    fn name(&self) -> String {
        "MetromIndexer".to_string()
    }
}
