use std::collections::HashSet;

use alloy::{
    primitives::{aliases::U24, keccak256, Address, B256},
    sol_types::{
        sol_data::{Address as SolAddress, Uint as SolUint},
        SolType,
    },
};
use serde::Deserialize;

use crate::types::amm_pool_id::AmmPoolId;

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum AmmPoolIdAlgorithm {
    // Uni v3 style (salt is keccak256(abi.encode(token0, token1, fee),
    // with fees being fixed tiers
    DeterministicFeeTiersAddress {
        deployer: Address,
        init_code_hash: B256,
        fee_tiers: Vec<u32>,
    },
    // Algebra integral style (salt is keccak256(abi.encode(token0, token1)
    DynamicFeeAddress {
        deployer: Address,
        init_code_hash: B256,
    },
    HashedAbiEncodedTokenAddresses,
}

impl AmmPoolIdAlgorithm {
    pub fn amm_pool_ids_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<AmmPoolId>> {
        let address_combinations =
            sorted_unique_addresses_combinations(base_token_addresses, quote_token_addresses);

        let pool_ids = match self {
            AmmPoolIdAlgorithm::DeterministicFeeTiersAddress {
                deployer,
                init_code_hash,
                fee_tiers,
            } => {
                let mut pool_ids = vec![];

                type Salt = (SolAddress, SolAddress, SolUint<24>);
                for (address0, address1) in address_combinations {
                    for fee_tier in fee_tiers {
                        let converted_fee_tier: U24 = (*fee_tier).try_into()?;
                        let computed_address = deployer.create2(
                            keccak256(Salt::abi_encode(&(address0, address1, converted_fee_tier))),
                            init_code_hash,
                        );
                        pool_ids.push(AmmPoolId::Address(computed_address));
                    }
                }

                pool_ids
            }
            AmmPoolIdAlgorithm::DynamicFeeAddress {
                deployer,
                init_code_hash,
            } => {
                type Salt = (SolAddress, SolAddress);

                address_combinations
                    .into_iter()
                    .map(|(address0, address1)| {
                        AmmPoolId::Address(deployer.create2(
                            keccak256(Salt::abi_encode(&(address0, address1))),
                            init_code_hash,
                        ))
                    })
                    .collect()
            }
            AmmPoolIdAlgorithm::HashedAbiEncodedTokenAddresses => {
                type Addresses = (SolAddress, SolAddress);

                address_combinations
                    .into_iter()
                    .map(|(address0, address1)| {
                        AmmPoolId::B256(keccak256(Addresses::abi_encode(&(address0, address1))))
                    })
                    .collect()
            }
        };

        Ok(pool_ids)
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
