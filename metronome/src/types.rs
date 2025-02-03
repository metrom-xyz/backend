pub mod campaigns;
pub mod config;
pub mod positions;
pub mod transactions;
pub mod updates;

use alloy::{
    network::Ethereum,
    providers::{
        fillers::{ChainIdFiller, FillProvider, JoinFill},
        Identity,
    },
};
use metrom_commons::clients::{RetryableReqwestProvider, RetryableReqwestTransport};

pub type MetromUpdaterProvider = FillProvider<
    JoinFill<Identity, ChainIdFiller>,
    RetryableReqwestProvider,
    RetryableReqwestTransport,
    Ethereum,
>;
