use std::{collections::HashMap, sync::Arc};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{types::chain_type::ChainType, unwrap_or_api_error};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{db::campaigns::CountedCampaigns, types::call_context::CallContext};

#[derive(Serialize, ToSchema, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// The project's slug
    pub slug: String,
    /// The campaigns count metadata
    pub campaigns: HashMap<ChainType, CountedCampaigns>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectsResponse {
    /// The projects metadata
    pub projects: Vec<Project>,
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
        return Ok(warp::reply::json(&GetProjectsResponse { projects: vec![] }));
    }

    let mut projects = if let Some(ref turtle) = call_context.turtle {
        match turtle.fetch_projects().await {
            Ok(projects) => projects,
            Err(err) => {
                tracing::warn!("Could not count Turtle campaigns, skipping: {err:?}");
                vec![]
            }
        }
    } else {
        vec![]
    };

    if let Some(ref yield_seeker) = call_context.yield_seeker {
        match yield_seeker.fetch_projects().await {
            Ok(ys_projects) => projects.extend(ys_projects),
            Err(err) => {
                tracing::warn!("Could not count YieldSeeker campaigns, skipping: {err:?}");
            }
        }
    }

    let mut futures = FuturesUnordered::<_>::new();
    for project in &call_context.projects {
        futures.push(
            call_context
                .db
                .count_campaigns_by_protocol(project.clone())
                .map_ok(|count| (project.clone(), count)),
        )
    }

    while let Some(result) = futures.next().await {
        let (slug, count) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not count campaigns for protocol"
        );
        projects.push(Project {
            slug,
            campaigns: count,
        });
    }

    Ok(warp::reply::json(&GetProjectsResponse { projects }))
}
