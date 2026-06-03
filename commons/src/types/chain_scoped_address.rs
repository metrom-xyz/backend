use std::fmt::{Debug, Display};

use alloy::hex::ToHexExt;
use serde::{Serialize, Serializer};

use crate::types::{address::Address, chain_type::ChainType};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ChainScopedAddress {
    pub chain_type: ChainType,
    pub address: Address,
}

impl ChainScopedAddress {
    pub fn new(chain_type: ChainType, address: impl Into<Address>) -> Self {
        Self {
            chain_type,
            address: address.into(),
        }
    }

    pub fn encode(&self) -> String {
        match self.chain_type {
            ChainType::Svm => bs58::encode(self.address.as_slice()).into_string(),
            ChainType::Evm | ChainType::Aptos | ChainType::Sui => {
                self.address.encode_hex_with_prefix()
            }
        }
    }
}

impl Display for ChainScopedAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.encode())
    }
}

impl Serialize for ChainScopedAddress {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(&self.encode())
    }
}
