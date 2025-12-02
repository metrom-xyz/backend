use std::collections::HashSet;

use alloy::{
    primitives::{B256, aliases::U24, keccak256},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Uint as SolUint},
    },
};
use serde::Deserialize;

use crate::types::{address::Address, amm_pool_id::AmmPoolId};

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum AmmPoolIdAlgorithm {
    // Uni v3 style (salt is keccak256(abi.encode(token0, token1, fee),
    // with fees being fixed tiers
    EvmDeterministicFeeTiersAddress {
        deployer: Address,
        init_code_hash: B256,
        fee_tiers: Vec<u32>,
    },
    // Algebra integral style (salt is keccak256(abi.encode(token0, token1)
    EvmDynamicFeeAddress {
        deployer: Address,
        init_code_hash: B256,
    },
    EvmHashedAbiEncodedTokenAddresses,
}

impl AmmPoolIdAlgorithm {
    pub fn amm_pool_ids_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<AmmPoolId>> {
        let address_combinations =
            sorted_unique_addresses_combinations(base_token_addresses, quote_token_addresses);

        let pool_addresses = match self {
            Self::EvmDeterministicFeeTiersAddress {
                deployer,
                init_code_hash,
                fee_tiers,
            } => {
                let deployer = deployer.as_b160()?;

                let mut pool_ids = vec![];

                type Salt = (SolAddress, SolAddress, SolUint<24>);
                for (address0, address1) in address_combinations {
                    for fee_tier in fee_tiers {
                        let converted_fee_tier: U24 = (*fee_tier).try_into()?;
                        let computed_address: Address = deployer
                            .create2(
                                keccak256(Salt::abi_encode(&(
                                    address0.as_b160()?,
                                    address1.as_b160()?,
                                    converted_fee_tier,
                                ))),
                                init_code_hash,
                            )
                            .into();
                        pool_ids.push(computed_address.into());
                    }
                }

                pool_ids
            }
            Self::EvmDynamicFeeAddress {
                deployer,
                init_code_hash,
            } => {
                let deployer = deployer.as_b160()?;

                type Salt = (SolAddress, SolAddress);

                let mut out = Vec::with_capacity(address_combinations.len());
                for (address0, address1) in address_combinations.into_iter() {
                    let address: Address = deployer
                        .create2(
                            keccak256(Salt::abi_encode(&(
                                address0.as_b160()?,
                                address1.as_b160()?,
                            ))),
                            init_code_hash,
                        )
                        .into();
                    out.push(address.into());
                }

                out
            }
            Self::EvmHashedAbiEncodedTokenAddresses => {
                type Addresses = (SolAddress, SolAddress);

                let mut out = Vec::with_capacity(address_combinations.len());
                for (address0, address1) in address_combinations.into_iter() {
                    let address: Address = keccak256(Addresses::abi_encode(&(
                        address0.as_b160()?,
                        address1.as_b160()?,
                    )))
                    .into();
                    out.push(address.into());
                }

                out
            }
        };

        Ok(pool_addresses)
    }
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
