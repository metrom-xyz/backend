pub mod concentrated;
pub mod stableswap;

use std::collections::{HashMap, HashSet};

use alloy::primitives::{ruint::FromUintError, Address};
use metrom_commons::{subgraphs::SerdeU256, types::amm::Amm};
use metrom_resolver_commons::TokenWithAddress;

use super::{convert_tvl, ConvertTvlError, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

#[derive(Debug, Clone)]
pub struct TokenWithTvl {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

impl From<TokenWithTvl> for TokenWithAddress {
    fn from(value: TokenWithTvl) -> Self {
        Self {
            address: value.address,
            decimals: value.decimals,
            name: value.name,
            symbol: value.symbol,
        }
    }
}

#[derive(Debug)]
pub struct ConcentratedPriceableAmmPool {
    pub address: Address,
    pub dex: String,
    pub amm: Amm,
    pub token0: TokenWithTvl,
    pub token1: TokenWithTvl,
    pub price: f64,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub struct StableSwapPriceableAmmPool {
    pub address: Address,
    pub dex: String,
    pub amm: Amm,
    pub token0: TokenWithTvl,
    pub token1: TokenWithTvl,
    pub token2: Option<TokenWithTvl>,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub enum PriceableAmmPool {
    Concentrated(ConcentratedPriceableAmmPool),
    StableSwap(StableSwapPriceableAmmPool),
}

#[async_trait::async_trait]
pub trait AmmSubgraphClient: Send + Sync + 'static {
    fn dex(&self) -> String;

    fn supports_get_all_pools_with_tvl(&self) -> bool;

    async fn fetch_priceable_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;
}

fn convert_subgraph_fee(
    fee: SerdeU256,
    fee_unit: Option<u32>,
) -> Result<Option<f64>, FromUintError<u32>> {
    Ok(if let Some(fee_unit) = fee_unit {
        let fee: u32 = fee.0.try_into()?;
        Some((fee as f64 / fee_unit as f64) * 100.0)
    } else {
        None
    })
}

fn sorted_unique_addresses_combinations(
    addresses0: Vec<Address>,
    addresses1: Vec<Address>,
) -> HashSet<(Address, Address)> {
    let mut set = HashSet::new();
    for address0 in addresses0 {
        for address1 in &addresses1 {
            let address1 = *address1;
            if address0 != address1 {
                set.insert(if address0 < address1 {
                    (address0, address1)
                } else {
                    (address1, address0)
                });
            }
        }
    }
    set
}
