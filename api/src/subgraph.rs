mod amm;
mod metrom;
mod queries;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SubgraphClientError {
    #[error("Could not parse URL")]
    Url(#[source] reqwest::Error),
    #[error("Could not build inner reqwest client from URL")]
    InnerClient(#[source] reqwest::Error),
}

pub use amm::{AmmSubgraphClient, FetchPoolInfoError};

pub use metrom::{
    CampaignsOrderBy, CampaignsOrderDirection, FetchSortedPaginatedCampaignsError,
    MetromSubgraphClient, SubgraphCampaign, SubgraphReward,
};
