use alloy::primitives::B256;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<B256>,
}
