use core::str;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::{primitives::Address, sol_types::SolCall};
use anyhow::Context;
use metrom_commons::{
    clients::get_chain_http_provider,
    contracts::{
        Erc20, Erc20Bytes32,
        Multicall3::{self, Call3, Multicall3Instance},
        Multicall3Client,
    },
};
use metrom_resolver_commons::Token;

use crate::db::Db;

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
    ) -> Result<Self, url::ParseError> {
        Ok(Self {
            chain_id,
            db,
            multicall3: Multicall3Instance::new(
                multicall3_address,
                get_chain_http_provider(chain_id, rpc_url).map(Arc::new)?,
            ),
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<(i32, HashMap<Address, Token>)> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_tokens(self.chain_id, &addresses)
            .await
            .context("Could not read tokens from the database")?;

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
            .context("An error occurred while multicalling")?
            .returnData;

        let mut unresolved_addresses = unresolved_addresses.into_iter();
        let mut to_cache = HashMap::new();
        for result in results.chunks(5) {
            let address = unresolved_addresses.next().context("No address")?;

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
            .context("Could not store resolved tokens to the database")?;

        Ok((self.chain_id, resolved))
    }
}

fn resolve_decimals(result: &Multicall3::Result) -> anyhow::Result<i32> {
    if !result.success {
        anyhow::bail!("The multicall failed");
    }

    Erc20::decimalsCall::abi_decode_returns(&result.returnData, false)
        .context("Could not decode return value")?
        ._0
        .try_into()
        .context("Could not convert decimals from U256 to i32")
}

fn resolve_symbol(
    string_result: &Multicall3::Result,
    bytes32_result: &Multicall3::Result,
) -> anyhow::Result<String> {
    if string_result.success {
        Ok(
            Erc20::symbolCall::abi_decode_returns(&string_result.returnData, true)
                .context("Could not decode return value")?
                ._0,
        )
    } else if bytes32_result.success {
        Ok(str::from_utf8(
            &Erc20Bytes32::symbolCall::abi_decode_returns(&bytes32_result.returnData, true)
                .context("Could not decode return value")?
                ._0
                .0,
        )
        .context("Could not convert symbol from bytes 32 to string")?
        .into())
    } else {
        anyhow::bail!("The multicall failed")
    }
}

fn resolve_name(
    string_result: &Multicall3::Result,
    bytes32_result: &Multicall3::Result,
) -> anyhow::Result<String> {
    if string_result.success {
        Ok(
            Erc20::nameCall::abi_decode_returns(&string_result.returnData, true)
                .context("Could not decode return value")?
                ._0,
        )
    } else if bytes32_result.success {
        Ok(str::from_utf8(
            &Erc20Bytes32::nameCall::abi_decode_returns(&bytes32_result.returnData, true)
                .context("Could not decode return value")?
                ._0
                .0,
        )
        .context("Could not convert name from bytes 32 to string")?
        .into())
    } else {
        anyhow::bail!("The multicall failed")
    }
}
