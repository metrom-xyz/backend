use std::fmt::{Debug, Display};

use alloy::{hex::ToHexExt, primitives::B256};
use serde::{Serialize, Serializer};
use thiserror::Error;

use crate::types::chain_type::ChainType;

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ChainScopedB256 {
    pub chain_type: ChainType,
    #[cfg_attr(feature = "utoipa", schema(value_type = String))]
    pub value: B256,
}

#[derive(Debug, Error)]
pub enum ChainScopedB256DecodeError {
    #[error("Could not decode base58 value: {0}")]
    Base58(#[source] bs58::decode::Error),
    #[error("Decoded value was not 32 bytes")]
    InvalidLength,
    #[error("Could not decode hex value: {0}")]
    Hex(#[source] alloy::hex::FromHexError),
}

impl ChainScopedB256 {
    pub fn new(chain_type: ChainType, value: B256) -> Self {
        Self { chain_type, value }
    }

    pub fn encode(&self) -> String {
        match self.chain_type {
            ChainType::Svm => bs58::encode(self.value.as_slice()).into_string(),
            ChainType::Evm | ChainType::Aptos | ChainType::Sui => {
                self.value.encode_hex_with_prefix()
            }
        }
    }

    pub fn decode(chain_type: ChainType, raw: &str) -> Result<B256, ChainScopedB256DecodeError> {
        match chain_type {
            ChainType::Svm => {
                let bytes = bs58::decode(raw)
                    .into_vec()
                    .map_err(ChainScopedB256DecodeError::Base58)?;
                if bytes.len() != 32 {
                    return Err(ChainScopedB256DecodeError::InvalidLength);
                }
                Ok(B256::from_slice(&bytes))
            }
            ChainType::Evm | ChainType::Aptos | ChainType::Sui => raw
                .parse::<B256>()
                .map_err(ChainScopedB256DecodeError::Hex),
        }
    }
}

impl Display for ChainScopedB256 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.encode())
    }
}

impl Serialize for ChainScopedB256 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.collect_str(&self.encode())
    }
}
