use alloy::{
    dyn_abi::DynSolValue,
    primitives::{B256, I256, U64, aliases::I24, keccak256, ruint},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Int as SolInt},
    },
};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use hypersync_client::{Decoder, format::FixedSizeData, simple_types::Event};
use metrom_commons::types::address::Address;

const I256_1_000_000: I256 = I256::from_raw(ruint::uint!(1_000_000_U256));

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

pub fn truncate_chars(s: String, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

type PositionIdTuple = (SolAddress, SolInt<24>, SolInt<24>);

pub fn get_direct_position_id(owner: Address, lower_tick_idx: i32, upper_tick_idx: i32) -> B256 {
    let lower_tick_idx_encodable: I24 = lower_tick_idx.try_into().unwrap();
    let upper_tick_idx_encodable: I24 = upper_tick_idx.try_into().unwrap();
    let encoded = PositionIdTuple::abi_encode_packed(&(
        owner.as_b160().unwrap(),
        lower_tick_idx_encodable,
        upper_tick_idx_encodable,
    ));
    keccak256(encoded)
}

pub fn fee_adjusted_amount(amount: I256, fee: i32) -> I256 {
    // fees are taken from the input amount, so if the given amount
    // is negative (i.e. removing from pool, we just leave the
    // amount unchanged)
    if amount.is_negative() {
        amount
    } else {
        let fee: I256 = fee.try_into().unwrap();
        amount * (I256_1_000_000 - fee) / I256_1_000_000
    }
}

pub fn token_id_to_bytes(token_id: &B256) -> &[u8] {
    let leading_zeroes = token_id.iter().take_while(|&&b| b == 0).count();
    &token_id[leading_zeroes..]
}

pub struct EventData {
    pub block_number: u64,
    pub timestamp: NaiveDateTime,
    pub tx_hash: FixedSizeData<32>,
    pub log_index: u64,
    pub address: Address,
    pub selector: B256,
    pub indexed: Vec<DynSolValue>,
    pub body: Vec<DynSolValue>,
}

impl EventData {
    pub fn new(decoder: &Decoder, event: Event) -> anyhow::Result<Self> {
        let decoded = decoder
            .decode_log(&event.log)
            .context("Error while decoding event")?
            .context("Tried to decode unsupported event")?;

        let block = event.block.context("No block in event entity")?;

        let timestamp = block
            .timestamp
            .clone()
            .context("No timestamp in block entity")?;
        let timestamp = timestamp
            .iter()
            .try_fold(0u64, |acc, b| acc.checked_shl(8)?.checked_add(*b as u64))
            .context("Overflow while trying to convert quantity bytes to block timestamp")?;
        let timestamp = DateTime::from_timestamp(timestamp as i64, 0)
            .with_context(|| format!("Could not build DateTime from epoch {timestamp}"))?
            .naive_utc();

        let block_number: u64 = event
            .log
            .block_number
            .context("No number in event entity")?
            .into();
        let tx_hash = event
            .log
            .transaction_hash
            .clone()
            .context("No hash in transaction entity")?;
        let log_index: u64 = event
            .log
            .log_index
            .context("No index in event entity")?
            .into();
        let address: Address = event
            .log
            .address
            .as_ref()
            .map(|address| address.into())
            .context("No address in event entity")?;

        let selector = decoded.selector.with_context(|| {
            format!("No selector in event at transaction hash {tx_hash}, index {log_index}")
        })?;

        Ok(Self {
            block_number,
            timestamp,
            tx_hash,
            log_index,
            address,
            selector,
            indexed: decoded.indexed,
            body: decoded.body,
        })
    }
}
