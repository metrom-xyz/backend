use std::{net::IpAddr, sync::Arc};

use serde::Deserialize;

use crate::{db::Db, jwt::Jwt};

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
    pub jwt_secret: String,
    pub exp_deadline_seconds: i64,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
}

pub struct CallContext {
    pub db: Arc<Db>,
    pub jwt: Jwt,
}
