use std::{collections::HashMap, net::IpAddr, sync::Arc};

use axum::{
    extract::FromRequestParts,
    http::{StatusCode, header, request::Parts},
};
use metrom_commons::http::ApiError;
use serde::Deserialize;

use crate::db::Db;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrandConfig {
    pub liquidity_land_endpoint: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub host: IpAddr,
    pub port: u16,
    pub brands: HashMap<String, BrandConfig>,
}

pub struct AppState {
    pub db: Arc<Db>,
    pub brands: HashMap<String, Arc<BrandConfig>>,
}

pub struct BrandCtx {
    pub slug: String,
    pub config: Arc<BrandConfig>,
}

impl FromRequestParts<Arc<AppState>> for BrandCtx {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let host = parts
            .headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| ApiError {
                status: StatusCode::NOT_FOUND,
                message: "Missing or invalid Host header".into(),
                cause: None,
            })?;

        let host_no_port = host.split(':').next().unwrap_or(host);
        let slug = host_no_port.split('.').next().unwrap_or("");

        let config = state.brands.get(slug).cloned().ok_or_else(|| ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("Unknown brand for host {host}"),
            cause: None,
        })?;

        Ok(BrandCtx {
            slug: slug.to_string(),
            config,
        })
    }
}
