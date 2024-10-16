use core::str;
use std::{
    collections::{HashMap, HashSet},
    str::Utf8Error,
    sync::Arc,
};

use alloy::{
    primitives::{ruint::FromUintError, Address},
    providers::ProviderBuilder,
    sol_types::SolCall,
};
use metrom_commons::{
    clients::{get_retryable_http_rpc_client, GetRetryableRpcHttpClientError},
    contracts::{
        Erc20, Erc20Bytes32,
        Multicall3::{self, Call3, Multicall3Instance},
        Multicall3Client,
    },
};
use serde::Serialize;
use thiserror::Error;

use crate::db::{Db, ReadDbError, WriteDbError};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Error, Debug)]
pub enum ResolveTokensError {
    #[error("Could not fetch tokens from the database")]
    ReadDb(#[source] ReadDbError),
    #[error("An error occurred while multicalling")]
    Multicall(#[source] alloy::contract::Error),
    #[error("Could not get the address related to the responses chunk")]
    NoAddress,
    #[error("Could not store resolved tokens to the database")]
    WriteDb(#[source] WriteDbError),
}

pub struct TokensResolver {
    chain_id: i32,
    db: Arc<Db>,
    multicall3: Multicall3Client,
}

impl TokensResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        rpc_url: String,
        multicall3_address: Address,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            db,
            multicall3: Multicall3Instance::new(
                multicall3_address,
                ProviderBuilder::new().on_client(get_retryable_http_rpc_client(rpc_url)?),
            ),
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<(i32, HashMap<Address, Token>), ResolveTokensError> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_tokens(self.chain_id, &addresses)
            .await
            .map_err(ResolveTokensError::ReadDb)?;

        let (unresolved_addresses, calls) =
            addresses
                .into_iter()
                .fold((HashSet::new(), vec![]), |mut acc, address| {
                    if resolved.contains_key(&address) {
                        return acc;
                    }

                    acc.0.insert(address);

                    acc.1.push(Call3 {
                        target: address,
                        callData: Erc20::decimalsCall::new(()).abi_encode().into(),
                        allowFailure: true,
                    });
                    acc.1.push(Call3 {
                        target: address,
                        callData: Erc20::symbolCall::new(()).abi_encode().into(),
                        allowFailure: true,
                    });
                    acc.1.push(Call3 {
                        target: address,
                        callData: Erc20Bytes32::symbolCall::new(()).abi_encode().into(),
                        allowFailure: true,
                    });
                    acc.1.push(Call3 {
                        target: address,
                        callData: Erc20::nameCall::new(()).abi_encode().into(),
                        allowFailure: true,
                    });
                    acc.1.push(Call3 {
                        target: address,
                        callData: Erc20Bytes32::nameCall::new(()).abi_encode().into(),
                        allowFailure: true,
                    });

                    acc
                });

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let results = self
            .multicall3
            .aggregate3(calls)
            .call()
            .await
            .map_err(ResolveTokensError::Multicall)?
            .returnData;

        let mut unresolved_addresses = unresolved_addresses.into_iter();
        let mut to_cache = HashMap::new();
        for result in results.chunks(5) {
            let address = unresolved_addresses
                .next()
                .ok_or(ResolveTokensError::NoAddress)?;

            let decimals_result = &result[0];
            let symbol_result = &result[1];
            let symbol_bytes32_result = &result[2];
            let name_result = &result[3];
            let name_bytes32_result = &result[4];

            let decimals = match resolve_decimals(decimals_result) {
                Ok(decimals) => decimals,
                Err(err) => {
                    tracing::warn!(
                        "Could not resolve decimals for token with address {address}, skipping: {err:?}"
                    );
                    continue;
                }
            };

            let symbol = match resolve_symbol(symbol_result, symbol_bytes32_result) {
                Ok(symbol) => symbol,
                Err(err) => {
                    tracing::warn!(
                        "Could not resolve symbol for token with address {address}, skipping: {err:?}"
                    );
                    continue;
                }
            };

            let name = match resolve_name(name_result, name_bytes32_result) {
                Ok(name) => name,
                Err(err) => {
                    tracing::warn!(
                        "Could not resolve name for token with address {address}, skipping: {err:?}"
                    );
                    continue;
                }
            };

            let resolved_token = Token {
                decimals,
                name,
                symbol,
            };

            resolved.insert(address, resolved_token.clone());
            to_cache.insert(address, resolved_token);
        }

        self.db
            .write_tokens(self.chain_id, to_cache)
            .await
            .map_err(ResolveTokensError::WriteDb)?;

        Ok((self.chain_id, resolved))
    }
}

#[derive(Error, Debug)]
pub enum ResolveDecimalsError {
    #[error("The multicall failed")]
    Failure,
    #[error("Could not decode return value")]
    DecodeReturn(#[source] alloy::sol_types::Error),
    #[error("Could not convert decimals from U256 to i32")]
    Convert(#[source] FromUintError<i32>),
}

fn resolve_decimals(result: &Multicall3::Result) -> Result<i32, ResolveDecimalsError> {
    if !result.success {
        return Err(ResolveDecimalsError::Failure);
    }

    Erc20::decimalsCall::abi_decode_returns(&result.returnData, false)
        .map_err(ResolveDecimalsError::DecodeReturn)?
        ._0
        .try_into()
        .map_err(ResolveDecimalsError::Convert)
}

#[derive(Error, Debug)]
pub enum ResolveSymbolError {
    #[error("The multicall failed")]
    Failure,
    #[error("Could not decode return value")]
    DecodeReturn(#[source] alloy::sol_types::Error),
    #[error("Could not convert symbol from bytes 32 to string")]
    Convert(#[source] Utf8Error),
}

fn resolve_symbol(
    string_result: &Multicall3::Result,
    bytes32_result: &Multicall3::Result,
) -> Result<String, ResolveSymbolError> {
    if string_result.success {
        Ok(
            Erc20::symbolCall::abi_decode_returns(&string_result.returnData, true)
                .map_err(ResolveSymbolError::DecodeReturn)?
                ._0,
        )
    } else if bytes32_result.success {
        Ok(str::from_utf8(
            &Erc20Bytes32::symbolCall::abi_decode_returns(&bytes32_result.returnData, true)
                .map_err(ResolveSymbolError::DecodeReturn)?
                ._0
                .0,
        )
        .map_err(ResolveSymbolError::Convert)?
        .into())
    } else {
        Err(ResolveSymbolError::Failure)
    }
}

#[derive(Error, Debug)]
pub enum ResolveNameError {
    #[error("The multicall failed")]
    Failure,
    #[error("Could not decode return value")]
    DecodeReturn(#[source] alloy::sol_types::Error),
    #[error("Could not convert name from bytes 32 to string")]
    Convert(#[source] Utf8Error),
}

fn resolve_name(
    string_result: &Multicall3::Result,
    bytes32_result: &Multicall3::Result,
) -> Result<String, ResolveNameError> {
    if string_result.success {
        Ok(
            Erc20::nameCall::abi_decode_returns(&string_result.returnData, true)
                .map_err(ResolveNameError::DecodeReturn)?
                ._0,
        )
    } else if bytes32_result.success {
        Ok(str::from_utf8(
            &Erc20Bytes32::nameCall::abi_decode_returns(&bytes32_result.returnData, true)
                .map_err(ResolveNameError::DecodeReturn)?
                ._0
                .0,
        )
        .map_err(ResolveNameError::Convert)?
        .into())
    } else {
        Err(ResolveNameError::Failure)
    }
}
