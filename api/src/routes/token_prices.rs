use metrom_commons::Address;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::types::CallContext;

#[derive(Deserialize)]
pub struct GetTokenPricesQuery {
    pub addresses: String,
}

pub async fn get_token_prices(
    mut call_context: CallContext,
    query: GetTokenPricesQuery,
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

    match call_context
        .token_prices_provider
        .get_multiple_token_prices(call_context.chain.name, addresses)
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
