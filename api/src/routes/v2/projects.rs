use std::{collections::HashMap, sync::Arc};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::unwrap_or_api_error;
use reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{db::campaigns::CountedCampaigns, types::call_context::CallContext};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Campaigns count metadata
    pub campaigns: CountedCampaigns,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectsResponse {
    /// The projects metadata
    pub projects: HashMap<String, Project>,
}

/// Gets projects.
///
/// Gets metadata about all the projects supported by Metrom.
#[utoipa::path(
    get,
    operation_id = "get-projects-v2",
    path = "/projects",
    tag = "Projects",
    responses(
        (
            status = 200,
            description = "Projects metadata.",
            body = GetProjectsResponse
        )
    )
)]
pub async fn get_projects(call_context: Arc<CallContext>) -> Result<impl Reply, Rejection> {
    if call_context.projects.is_empty() {
        return Ok(warp::reply::json(&GetProjectsResponse {
            projects: HashMap::new(),
        }));
    }

    let mut futures: FuturesUnordered<_> = call_context
        .projects
        .iter()
        .cloned()
        .map(|project| {
            call_context
                .db
                .count_campaigns_by_protocol(project.clone())
                .map_ok(|count| (project, count))
        })
        .collect();

    let mut projects = HashMap::new();
    while let Some(result) = futures.next().await {
        let (project, count) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not count campaigns for protocol"
        );
        projects.insert(project, Project { campaigns: count });
    }

    Ok(warp::reply::json(&GetProjectsResponse { projects }))
}
