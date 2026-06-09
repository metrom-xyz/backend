use alloy::primitives::U256;
use anyhow::Context;
use carbon_core::deserialize::CarbonDeserialize;
use carbon_orca_whirlpool_decoder::{PROGRAM_ID, accounts::whirlpool::Whirlpool};
use chrono::{DateTime, NaiveDateTime};
use governor::DefaultDirectRateLimiter;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use solana_account_decoder_client_types::{UiAccountEncoding, UiDataSliceConfig};
use solana_client::{
    nonblocking::rpc_client::RpcClient,
    rpc_config::{RpcAccountInfoConfig, RpcProgramAccountsConfig},
    rpc_filter::{Memcmp, RpcFilterType},
};
use solana_commitment_config::CommitmentConfig;
use solana_pubkey::Pubkey;

use crate::db::Db;

const POSITION_DISCRIMINATOR: [u8; 8] = [0xaa, 0xbc, 0x8f, 0xe4, 0x7a, 0x40, 0xf7, 0xd0];
const POSITION_WHIRLPOOL_OFFSET: usize = 8;

// Position account field offsets, relative to the start of the account.
const POSITION_MINT_OFFSET: usize = 40;
const POSITION_FIELDS_LEN: usize = 56; // mint(32) + liquidity(16) + tick_lower(4) + tick_upper(4)
const ACCOUNT_BATCH: usize = 100;

struct SeedPosition {
    account: Pubkey,
    mint: Pubkey,
    liquidity: u128,
    tick_lower: i32,
    tick_upper: i32,
}

pub async fn bootstrap_pool(
    db: &Db,
    chain_adapter_client: &ChainAdapterClient,
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    chain_id: i32,
    pool: &Pubkey,
) -> anyhow::Result<u64> {
    limiter.until_ready().await;
    let response = rpc
        .get_account_with_commitment(pool, CommitmentConfig::finalized())
        .await
        .with_context(|| format!("Could not fetch Whirlpool account {pool}"))?;

    let slot = response.context.slot;
    let account = response
        .value
        .with_context(|| format!("Whirlpool account {pool} does not exist"))?;

    let whirlpool = Whirlpool::deserialize(account.data.as_slice())
        .with_context(|| format!("Could not decode Whirlpool account {pool}"))?;

    limiter.until_ready().await;
    let timestamp = rpc
        .get_block_time(slot)
        .await
        .ok()
        .and_then(|time| DateTime::from_timestamp(time, 0))
        .map(|time| time.naive_utc())
        .with_context(|| format!("Could not fetch block time for slot {slot}"))?;

    let positions = fetch_pool_positions(rpc, limiter, pool)
        .await
        .with_context(|| format!("Could not fetch positions for whirlpool {pool}"))?;

    let pool_id = Address::B256(pool.to_bytes().into());

    let mut batch_db = db.begin_indexing().await?;
    let result = seed(
        &batch_db,
        chain_adapter_client,
        chain_id,
        slot,
        timestamp,
        pool_id,
        &whirlpool,
        &positions,
    )
    .await;

    match result {
        Ok(()) => batch_db
            .commit()
            .await
            .context("Could not commit bootstrap")?,
        Err(err) => {
            if let Err(rb_err) = batch_db.rollback().await {
                tracing::error!("Could not rollback bootstrap after error: {rb_err:?}");
            }
            return Err(err);
        }
    }

    tracing::info!(
        positions = positions.len(),
        "Bootstrapped whirlpool {pool} at slot {slot}"
    );
    Ok(slot)
}

/// Two-phase fetch to stay robust on large pools: a light gPA returning only
/// the position-account pubkeys (zero-length data slice), then chunked
/// getMultipleAccounts carrying only the needed fields. memcmp cannot express
/// "liquidity != 0", so zero-liquidity positions are dropped client-side.
async fn fetch_pool_positions(
    rpc: &RpcClient,
    limiter: &DefaultDirectRateLimiter,
    pool: &Pubkey,
) -> anyhow::Result<Vec<SeedPosition>> {
    let pubkey_only = RpcProgramAccountsConfig {
        filters: Some(vec![
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(0, POSITION_DISCRIMINATOR.to_vec())),
            RpcFilterType::Memcmp(Memcmp::new_raw_bytes(
                POSITION_WHIRLPOOL_OFFSET,
                pool.to_bytes().to_vec(),
            )),
        ]),
        account_config: RpcAccountInfoConfig {
            encoding: Some(UiAccountEncoding::Base64),
            data_slice: Some(UiDataSliceConfig {
                offset: 0,
                length: 0,
            }),
            commitment: Some(CommitmentConfig::finalized()),
            min_context_slot: None,
        },
        with_context: None,
        sort_results: None,
    };

    limiter.until_ready().await;
    let position_accounts: Vec<Pubkey> = rpc
        .get_program_ui_accounts_with_config(&PROGRAM_ID, pubkey_only)
        .await?
        .into_iter()
        .map(|(account, _)| account)
        .collect();

    tracing::info!(
        "Fetched {} positions while bootstrapping",
        position_accounts.len()
    );

    let fields_config = RpcAccountInfoConfig {
        encoding: Some(UiAccountEncoding::Base64),
        data_slice: Some(UiDataSliceConfig {
            offset: POSITION_MINT_OFFSET,
            length: POSITION_FIELDS_LEN,
        }),
        commitment: Some(CommitmentConfig::finalized()),
        min_context_slot: None,
    };

    let mut out = Vec::with_capacity(position_accounts.len());
    for (i, chunk) in position_accounts.chunks(ACCOUNT_BATCH).enumerate() {
        tracing::info!("Fetching positions on batch {}", i + 1);

        limiter.until_ready().await;
        let accounts = rpc
            .get_multiple_ui_accounts_with_config(chunk, fields_config.clone())
            .await?
            .value;
        let accounts_len = accounts.len();
        for (account, fetched) in chunk.iter().zip(accounts) {
            let Some(data) = fetched.and_then(|ui| ui.data.decode()) else {
                continue;
            };
            if data.len() < POSITION_FIELDS_LEN {
                continue;
            }
            let liquidity = u128::from_le_bytes(data[32..48].try_into().unwrap());
            if liquidity == 0 {
                continue;
            }
            out.push(SeedPosition {
                account: *account,
                mint: Pubkey::try_from(&data[0..32]).unwrap(),
                liquidity,
                tick_lower: i32::from_le_bytes(data[48..52].try_into().unwrap()),
                tick_upper: i32::from_le_bytes(data[52..56].try_into().unwrap()),
            });
        }

        tracing::info!("Fetched {} positions on batch {}", accounts_len, i + 1);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
async fn seed(
    batch_db: &crate::db::BatchDb,
    chain_adapter_client: &ChainAdapterClient,
    chain_id: i32,
    slot: u64,
    timestamp: NaiveDateTime,
    pool_id: Address,
    whirlpool: &Whirlpool,
    positions: &[SeedPosition],
) -> anyhow::Result<()> {
    batch_db
        .create_pool(
            chain_adapter_client,
            chain_id,
            slot,
            timestamp,
            pool_id,
            Address::B256(whirlpool.token_mint_a.to_bytes().into()),
            Address::B256(whirlpool.token_mint_b.to_bytes().into()),
            whirlpool.fee_rate as i32,
            whirlpool.tick_spacing as i32,
            whirlpool.tick_current_index,
            U256::from(whirlpool.sqrt_price),
            U256::from(whirlpool.liquidity),
        )
        .await?;

    for position in positions {
        let position_id = Address::B256(position.account.to_bytes().into());
        let position_mint = Address::B256(position.mint.to_bytes().into());
        batch_db
            .ensure_position(
                chain_id,
                pool_id,
                position_id,
                Some(position_mint),
                Address::ZERO_B256,
                position.tick_lower,
                position.tick_upper,
            )
            .await?;
        batch_db
            .change_position_liquidity(
                chain_id,
                slot,
                timestamp,
                pool_id,
                position_id,
                U256::from(position.liquidity),
                true,
            )
            .await?;
    }

    batch_db
        .update_checkpointing(chain_id, pool_id, slot, timestamp)
        .await?;

    Ok(())
}
