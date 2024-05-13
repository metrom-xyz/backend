mod db;
mod routes;
mod types;

use std::{collections::HashMap, env, fs::File, io, path::PathBuf, sync::Arc};

use metrom_commons::BigUint;
use thiserror::Error;
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};
use types::Config;
use warp::Filter;

use crate::{db::Db, routes::claims::GetClaimsQuery};

macro_rules! unwrap_or_exit_with_message {
    ($res:expr, $before_exit:expr) => {{
        let result = $res;
        if let Err(err) = result {
            $before_exit(err);
            std::process::exit(1);
        } else {
            result.unwrap()
        }
    }};
}

#[derive(Error, Debug)]
enum SetupTracingError {
    #[error("Could not setup env filter")]
    EnvFilter(#[source] FromEnvError),
    #[error("Could not setup global default subscriber")]
    Subscriber(#[source] SetGlobalDefaultError),
}

fn setup_tracing() -> Result<(), SetupTracingError> {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .map_err(SetupTracingError::EnvFilter)?;

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    tracing::subscriber::set_global_default(subscriber).map_err(SetupTracingError::Subscriber)
}

#[derive(Error, Debug)]
enum GetConfigError {
    #[error("Could not get base project dir")]
    ProjectDir,
    #[error("Could not open config file")]
    Open(#[source] io::Error),
    #[error("Could not deserialize config")]
    Deserialize(#[source] serde_yaml::Error),
}

async fn get_config() -> Result<Config, GetConfigError> {
    let path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        directories::ProjectDirs::from("xyz", "metrom", "backend")
            .map(|dirs| PathBuf::from(dirs.config_dir()))
            .ok_or(GetConfigError::ProjectDir)?
    };

    tracing::info!(path = path.to_str(), "Reading config");
    let file = File::open(path).map_err(GetConfigError::Open)?;

    serde_yaml::from_reader(file).map_err(GetConfigError::Deserialize)
}

pub async fn start() {
    unwrap_or_exit_with_message!(setup_tracing(), |err| println!(
        "Could not setup tracing: {:?}",
        err
    ));

    let config = unwrap_or_exit_with_message!(
        get_config().await,
        |err| tracing::error!(error=?err,"Could not read config")
    );

    let mut supported_chains = HashMap::<String, BigUint>::new();
    for (chain_id, chain_name) in config.api.supported_chains {
        supported_chains.insert(chain_name, chain_id);
    }
    let supported_chains = Arc::new(supported_chains);

    let db = unwrap_or_exit_with_message!(
        Db::connect(&config.db).await,
        |err| tracing::error!(error=?err, "Could not get database connection pool")
    );

    let base = warp::path::param::<String>().and_then(move |passed_chain_name| {
        let supported_chains_clone = supported_chains.clone();
        async move {
            let chain_id = supported_chains_clone.get(&passed_chain_name);
            if let Some(chain_id) = chain_id {
                Ok(chain_id.clone())
            } else {
                Err(warp::reject::not_found())
            }
        }
    });

    let get_claims = base
        .and(warp::get())
        .and(warp::path("claims"))
        .and(warp::query::<GetClaimsQuery>())
        .and(warp::any().map(move || db.clone()))
        .and_then(routes::claims::get_claims)
        .with(
            warp::cors()
                .allow_any_origin()
                .allow_method(warp::http::Method::GET)
                .allow_header("Content-Type")
                .max_age(600),
        );

    warp::serve(get_claims)
        .run((config.api.host, config.api.port))
        .await;
}
