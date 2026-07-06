use std::{collections::HashMap, sync::Arc};

use axum::{Json, extract::State};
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
    /// The campaigns count metadata, by chain type.
    pub campaigns: HashMap<ChainType, CountedCampaigns>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectsResponse {
    /// The projects with their campaign counts.
    pub projects: Vec<Project>,
}

/// Gets projects.
///
/// Gets the slug and per-chain campaign counts of every protocol that currently
/// has campaigns, plus external (Turtle, YieldSeeker) projects.
#[utoipa::path(
    get,
    operation_id = "get-projects-v2",
    path = "/projects",
    tag = "Projects",
    responses(
        (
            status = 200,
            description = "Projects with campaign counts.",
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

    if let Some(ref afx) = call_context.afx {
        match afx.fetch_projects().await {
            Ok(afx_projects) => projects.extend(afx_projects),
            Err(err) => {
                tracing::warn!("Could not count AFX campaigns, skipping: {err:?}");
            }
        }
    }

    let slugs: Vec<String> = call_context
        .db
        .list_protocols()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not list campaign protocols".into(),
            cause: Some(cause),
        })?
        .into_iter()
        .collect();

    let mut counts = call_context
        .db
        .count_campaigns_grouped_by_protocols(&slugs)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not count campaigns for protocols".into(),
            cause: Some(cause),
        })?;

    for slug in slugs {
        let campaigns = counts.remove(&slug).unwrap_or_default();
        projects.push(Project { slug, campaigns });
    }

    Ok(Json(GetProjectsResponse { projects }))
}
