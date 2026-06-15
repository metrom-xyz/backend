use std::{collections::HashMap, sync::Arc};

use axum::{Json, extract::State};
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{http::ApiError, types::chain_type::ChainType};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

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
pub async fn get_projects(
    State(call_context): State<Arc<CallContext>>,
) -> Result<Json<GetProjectsResponse>, ApiError> {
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

    let slugs = call_context
        .db
        .list_protocols()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not list campaign protocols".into(),
            cause: Some(cause),
        })?;

    let mut futures = FuturesUnordered::<_>::new();
    for slug in slugs {
        futures.push(
            call_context
                .db
                .count_campaigns_by_protocol(slug.clone())
                .map_ok(move |count| (slug, count)),
        )
    }

    while let Some(result) = futures.next().await {
        let (slug, count) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not count campaigns for protocol".into(),
            cause: Some(cause),
        })?;
        projects.push(Project {
            slug,
            campaigns: count,
        });
    }

    Ok(Json(GetProjectsResponse { projects }))
}
