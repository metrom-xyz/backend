use std::collections::HashMap;

use alloy::primitives::I256;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::{
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_normalized_address_string,
};
use metrom_commons::types::{
    address::Address,
    serde::{SerdeAddress, SerdeBytes, SerdeU256},
};
use serde::Deserialize;

use crate::db::BatchDb;

#[derive(Deserialize)]
struct CoinType {
    pub struct_name: SerdeBytes,
}

impl CoinType {
    pub fn decoded_asset_name(&self) -> anyhow::Result<String> {
        String::from_utf8(self.struct_name.0.to_vec()).context("Invalid UTF-8 asset symbol")
    }
}

#[derive(Deserialize)]
struct SendData {
    pub amount_ld: SerdeU256,
    pub coin_type: CoinType,
}

pub async fn handle_standard_send<'a>(
    tracked_assets: &HashMap<String, Address>,
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing send event");

    let event_data: SendData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for send event")?;
    let asset_name = event_data.coin_type.decoded_asset_name()?;
    let asset = if let Some(address) = tracked_assets.get(&asset_name) {
        address
    } else {
        tracing::warn!(
            "Detected send operation for unknown asset with name {asset_name}, ignoring"
        );
        return Ok(());
    };

    let amount: I256 = event_data
        .amount_ld
        .0
        .try_into()
        .context("Could not convert amount to I256")?;

    context
        .db
        .insert_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            *asset,
            context.transaction.sender,
            -amount,
        )
        .await
        .context("Could not insert event in the database")?;

    tracing::info!("Send successfully processed");

    Ok(())
}

#[derive(Deserialize)]
struct ReceiveData {
    pub amount_ld: SerdeU256,
    pub coin_type: CoinType,
    pub receiver: SerdeAddress,
}

pub async fn handle_standard_receive<'a>(
    tracked_assets: &HashMap<String, Address>,
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing receive event");

    let event_data: ReceiveData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for receive event")?;

    let amount: I256 = event_data
        .amount_ld
        .0
        .try_into()
        .context("Could not convert amount to I256")?;
    let asset_name = event_data.coin_type.decoded_asset_name()?;
    let asset = if let Some(address) = tracked_assets.get(&asset_name) {
        address
    } else {
        tracing::warn!(
            "Detected receive operation for unknown asset with name {asset_name}, ignoring"
        );
        return Ok(());
    };

    context
        .db
        .insert_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            *asset,
            event_data.receiver.0,
            amount,
        )
        .await
        .context("Could not insert event in the database")?;

    tracing::info!("Receive successfully processed");

    Ok(())
}

#[derive(Deserialize)]
struct DepositAndBurnData {
    pub amount: SerdeU256,
    pub depositor: SerdeAddress,
    pub burn_token: SerdeAddress,
}

pub async fn handle_usdc_cctp_send<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing USDC CCTP send event");

    let event_data: DepositAndBurnData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for CCTP USDC send event")?;

    let amount: I256 = event_data
        .amount
        .0
        .try_into()
        .context("Could not convert amount to I256")?;

    context
        .db
        .insert_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            event_data.burn_token.0,
            event_data.depositor.0,
            -amount,
        )
        .await
        .context("Could not insert event in the database")?;

    tracing::info!("Receive successfully processed");

    Ok(())
}

#[derive(Deserialize)]
struct MintAndWithdrawData {
    pub amount: SerdeU256,
    pub mint_recipient: SerdeAddress,
    pub mint_token: SerdeAddress,
}

pub async fn handle_usdc_cctp_receive<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing USDC CCTP receive event");

    let event_data: MintAndWithdrawData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for CCTP USDC receive event")?;

    let amount: I256 = event_data
        .amount
        .0
        .try_into()
        .context("Could not convert amount to I256")?;

    context
        .db
        .insert_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            event_data.mint_token.0,
            event_data.mint_recipient.0,
            amount,
        )
        .await
        .context("Could not insert event in the database")?;

    tracing::info!("Receive successfully processed");

    Ok(())
}

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: &'a BatchDb,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}

pub struct EventsProcessor {
    pub chain_id: i32,
    pub oft_address: Address,
    pub usdc_cctp_address: Address,
    pub tracked_assets: HashMap<String, Address>,
}

impl EventsProcessor {
    fn oft_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.oft_address),
            type_str
        )
    }

    fn usdc_cctp_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.usdc_cctp_address),
            type_str
        )
    }
}

#[async_trait::async_trait]
impl AptosProcessor<BatchDb> for EventsProcessor {
    async fn process(
        &mut self,
        db: &mut BatchDb,
        transactions: Vec<ProcessableTransaction>,
    ) -> anyhow::Result<()> {
        for transaction in &transactions {
            for (i, event) in transaction.events.iter().enumerate() {
                let event_type = event.type_str.clone();

                let handler_context = EventHandlerContext {
                    db,
                    chain_id: self.chain_id,
                    transaction,
                    event_index: i,
                    event,
                };

                if event_type == self.oft_event_signature("coin_bridge::SendEvent") {
                    handle_standard_send(&self.tracked_assets, handler_context)
                        .await
                        .context("Could not process standard send event")?;
                } else if event_type == self.oft_event_signature("coin_bridge::ReceiveEvent") {
                    handle_standard_receive(&self.tracked_assets, handler_context)
                        .await
                        .context("Could not process standard receive event")?;
                } else if event_type
                    == self.usdc_cctp_event_signature("token_messenger::DepositForBurn")
                {
                    handle_usdc_cctp_send(handler_context)
                        .await
                        .context("Could not process USDC CCTP send event")?;
                } else if event_type
                    == self.usdc_cctp_event_signature("token_messenger::MintAndWithdraw")
                {
                    handle_usdc_cctp_receive(handler_context)
                        .await
                        .context("Could not process USDC CCTP receive event")?;
                }
            }
        }

        Ok(())
    }
}
