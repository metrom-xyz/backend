use reqwest_middleware::reqwest::header::{AUTHORIZATION, HeaderMap};

use crate::{GqlClient, GqlClientError};

pub mod fungible_assets;
pub mod utils;

pub struct AptosIndexerApiClient {
    client: GqlClient,
}

impl AptosIndexerApiClient {
    pub fn new(url: String, api_token: String) -> Result<Self, GqlClientError> {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            AUTHORIZATION,
            format!("Bearer {api_token}").parse().unwrap(),
        );

        Ok(Self {
            client: GqlClient::new_with_headers(url, default_headers)?,
        })
    }
}
