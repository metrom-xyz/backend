pub mod projects;

use std::sync::Arc;

use axum::{Router, routing::get};
use utoipa::OpenApi;

use crate::types::call_context::CallContext;

#[derive(OpenApi)]
#[openapi(paths(projects::get_projects))]
pub struct ApiDoc;

pub fn router() -> Router<Arc<CallContext>> {
    Router::new().route("/projects", get(projects::get_projects))
}
