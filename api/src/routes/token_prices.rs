use std::sync::Arc;

use metrom_commons::Address;
use serde::Deserialize;
use tokio::sync::Mutex;
use warp::{Rejection, Reply};

use crate::{token_prices_provider::TokenPricesProvider, types::ChainInfo};

#[derive(Deserialize)]
pub struct GetTokenPricesQuery {
    pub addresses: String,
}

pub async fn get_token_prices(
    chain_info: ChainInfo,
    query: GetTokenPricesQuery,
    token_prices_provider: Arc<Mutex<TokenPricesProvider>>,
) -> Result<Box<dyn Reply>, Rejection> {
    let mut addresses = vec![];
    for address in query.addresses.split(",") {
        match address.parse::<Address>() {
            Ok(address) => {
                addresses.push(address);
            }
            Err(err) => {
                tracing::error!("Could not parse address from string {}: {:?}", address, err);
                return Ok(Box::new(warp::reply::with_status(
                    warp::reply::reply(),
                    warp::http::StatusCode::BAD_REQUEST,
                )));
            }
        }
    }

    match token_prices_provider
        .lock()
        .await
        .get_multiple_token_prices(chain_info.name, addresses)
        .await
    {
        Ok(prices) => Ok(Box::new(warp::reply::json(&prices))),
        Err(err) => {
            tracing::error!("Could not fetch token prices from DefiLlama: {:?}", err);
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    }
}
