pub mod amm_client;
pub mod blocks_client;
pub mod metrom_client;
mod queries;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SubgraphClientError {
    #[error("Could not parse URL")]
    Url(#[from] reqwest::Error),
    #[error("Could not build inner reqwest client from URL")]
    InnerClient(#[source] reqwest::Error),
}
