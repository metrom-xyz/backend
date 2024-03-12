mod documentation;
mod specifications;

use warp::Filter;

use crate::commons::ApiConfig;

pub async fn serve(config: ApiConfig) -> anyhow::Result<()> {
    warp::serve(documentation::handlers().or(specifications::handlers()))
        .run((config.host, config.port))
        .await;

    Ok(())
}
