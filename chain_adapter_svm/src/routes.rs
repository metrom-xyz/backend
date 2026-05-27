pub mod addresses;
pub mod blocks;
pub mod campaigns;
pub mod tokens;

use std::collections::HashSet;

use anchor_lang::prelude::Pubkey;
use axum::http::StatusCode;
use metrom_commons::{
    http::ApiError, types::address::Address, utils::decode_vector_query,
};

pub(crate) fn decode_pubkey_query(query: &str, label: &str) -> Result<HashSet<Pubkey>, ApiError> {
    let addresses = decode_vector_query::<Address>(query.to_string()).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: format!("Could not decode {label} addresses {query} in query"),
        cause: Some(cause.into()),
    })?;
    addresses
        .into_iter()
        .map(|address| {
            address
                .as_b256()
                .map(|b256| Pubkey::new_from_array(b256.0.0))
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Could not convert {label} address {address} to a 256-bit pubkey"
                    ),
                    cause: Some(cause),
                })
        })
        .collect()
}
