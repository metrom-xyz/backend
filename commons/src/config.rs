use std::{
    env::{self, VarError},
    fs::File,
    io,
};

use serde::de::DeserializeOwned;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum GetConfigError {
    #[error("No CONFIG_PATH env is set")]
    NoConfigPath(#[source] VarError),
    #[error("No config file was found")]
    NoConfig(#[source] io::Error),
    #[error("Could not deserialize config file")]
    Deserialize(#[source] serde_yaml::Error),
}

pub fn get<C: DeserializeOwned>() -> Result<C, GetConfigError> {
    let path = env::var("CONFIG_PATH").map_err(GetConfigError::NoConfigPath)?;
    let file = File::open(path).map_err(GetConfigError::NoConfig)?;
    serde_yaml::from_reader(file).map_err(GetConfigError::Deserialize)
}
