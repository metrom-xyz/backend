use std::collections::HashMap;

use alloy::primitives::{B256, U256};
use metrom_commons::types::address::Address;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Token {
    /// Number of decimals the token uses
    pub decimals: i32,
    /// The symbol of the token
    pub symbol: String,
    /// The name of the token
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConcentratedLiquidityAmmPoolToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub balance: U256,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConcentratedLiquidityAmmPool {
    pub factory: Address,
    pub token_0: ConcentratedLiquidityAmmPoolToken,
    pub token_1: ConcentratedLiquidityAmmPoolToken,
    pub fee: u32,
    pub tick: i32,
    pub sqrt_price_x96: U256,
    pub liquidity: U256,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedTokenRates {
    pub reward_tokens: HashMap<Address, U256>,
    pub fee_tokens: HashMap<Address, U256>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SetMinimumTokenRateBundle {
    pub token_address: Address,
    pub minimum_rate: U256,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWhitelistedTokenRatesRequestBody {
    pub reward_tokens: Vec<SetMinimumTokenRateBundle>,
    pub fee_tokens: Vec<SetMinimumTokenRateBundle>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DistributeRewardsBundle {
    pub campaign_id: B256,
    pub root: B256,
    pub data: B256,
}
