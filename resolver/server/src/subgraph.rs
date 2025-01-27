pub mod amms;
pub mod liquity_v2;

use std::{num::ParseFloatError, time::Duration};

use alloy::primitives::{
    utils::{format_units, UnitsError},
    U256,
};
use thiserror::Error;

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;

#[derive(Error, Debug)]
pub enum ConvertTvlError {
    #[error("Could not format TVL")]
    Format(#[source] UnitsError),
    #[error("Could not parse TVL")]
    Parse(#[source] ParseFloatError),
}

pub fn convert_tvl(decimals: i32, tvl: U256) -> Result<f64, ConvertTvlError> {
    let tvl = format_units(tvl, decimals as u8).map_err(ConvertTvlError::Format)?;
    let tvl: f64 = tvl.parse().map_err(ConvertTvlError::Parse)?;
    Ok(tvl)
}
