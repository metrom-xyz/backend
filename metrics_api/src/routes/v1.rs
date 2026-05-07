pub mod base;

use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(paths(base::get_base))]
pub struct ApiDoc;
