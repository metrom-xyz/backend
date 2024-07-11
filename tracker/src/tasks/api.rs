use warp::Filter;

use crate::{
    commons::ApiConfig,
    db::Db,
    routes::{self, tvl_measurements::TvlMeasurementsQuery},
};

pub async fn serve_api(config: ApiConfig, db: Db) {
    let get_tvl_measurement_endpoint = warp::get()
        .and(warp::path("tvl"))
        .and(warp::path::end())
        .and(warp::any().map(move || db.clone()))
        .and(warp::query::<TvlMeasurementsQuery>())
        .and_then(routes::tvl_measurements::get_measurements);

    warp::serve(get_tvl_measurement_endpoint)
        .run((config.host, config.port))
        .await;
}
