use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{Json, extract::State};
use metrom_commons::{http::ApiError, types::chain_type::ChainType};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    db::{campaigns::CountedCampaigns, projects::ProjectMetadata},
    routes::v2::projects::Project as ProjectCounts,
    types::call_context::CallContext,
};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetailedProject {
    #[serde(flatten)]
    pub metadata: ProjectMetadata,
    /// The campaigns count metadata, by chain type.
    pub campaigns: HashMap<ChainType, CountedCampaigns>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetDetailedProjectsResponse {
    /// The projects with their full metadata and campaign counts.
    pub projects: Vec<DetailedProject>,
}

/// Gets projects.
///
/// Gets the full metadata plus per-chain campaign counts for every registered
/// project.
#[utoipa::path(
    get,
    operation_id = "get-projects-v3",
    path = "/projects",
    tag = "Projects",
    responses(
        (
            status = 200,
            description = "Projects with metadata and campaign counts.",
            body = GetDetailedProjectsResponse
        )
    )
)]
pub async fn get_projects(
    State(call_context): State<Arc<CallContext>>,
) -> Result<Json<GetDetailedProjectsResponse>, ApiError> {
    let metadata = call_context
        .db
        .list_project_metadata()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not fetch project registry".into(),
            cause: Some(cause),
        })?;

    let slugs: Vec<String> = metadata
        .iter()
        .map(|project| project.slug.clone())
        .collect();

    let turtle = async {
        match call_context.turtle.as_ref() {
            Some(turtle) => match turtle.fetch_projects().await {
                Ok(list) => list,
                Err(err) => {
                    tracing::warn!("Could not fetch Turtle project counts, skipping: {err:?}");
                    vec![]
                }
            },
            None => vec![],
        }
    };
    let yield_seeker = async {
        match call_context.yield_seeker.as_ref() {
            Some(yield_seeker) => match yield_seeker.fetch_projects().await {
                Ok(list) => list,
                Err(err) => {
                    tracing::warn!("Could not fetch YieldSeeker project counts, skipping: {err:?}");
                    vec![]
                }
            },
            None => vec![],
        }
    };
    let afx = async {
        match call_context.afx.as_ref() {
            Some(afx) => match afx.fetch_projects().await {
                Ok(list) => list,
                Err(err) => {
                    tracing::warn!("Could not fetch AFX project counts, skipping: {err:?}");
                    vec![]
                }
            },
            None => vec![],
        }
    };

    let (turtle_counts, yield_seekeer_counts, afx_counts, db_counts, campaign_slugs) = tokio::join!(
        turtle,
        yield_seeker,
        afx,
        call_context.db.count_campaigns_grouped_by_protocols(&slugs),
        call_context.db.list_protocols(),
    );

    let mut external_counts = HashMap::new();
    merge_counts(&mut external_counts, turtle_counts);
    merge_counts(&mut external_counts, yield_seekeer_counts);
    merge_counts(&mut external_counts, afx_counts);

    let mut db_counts = db_counts.map_err(|cause| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "Could not count campaigns for protocols".into(),
        cause: Some(cause),
    })?;

    let registered: HashSet<&str> = metadata
        .iter()
        .map(|project| project.slug.as_str())
        .collect();
    match campaign_slugs {
        Ok(campaign_slugs) => {
            for slug in &campaign_slugs {
                if !registered.contains(slug.as_str()) {
                    tracing::warn!(
                        "Protocol {slug} has campaigns but no project registry entry; not listed in v3 projects"
                    );
                }
            }
        }
        Err(err) => tracing::warn!("Could not list campaign protocols for registry check: {err:?}"),
    }

    let projects = metadata
        .into_iter()
        .map(|metadata| {
            let mut campaigns = db_counts.remove(&metadata.slug).unwrap_or_default();
            if let Some(external) = external_counts.remove(&metadata.slug) {
                merge_into(&mut campaigns, external);
            }
            DetailedProject {
                metadata,
                campaigns,
            }
        })
        .collect();

    for slug in external_counts.keys() {
        tracing::warn!(
            "External provider reported campaigns for slug {slug} with no project registry entry; not counted in v3 projects"
        );
    }

    Ok(Json(GetDetailedProjectsResponse { projects }))
}

fn merge_counts(
    out: &mut HashMap<String, HashMap<ChainType, CountedCampaigns>>,
    projects: Vec<ProjectCounts>,
) {
    for project in projects {
        merge_into(out.entry(project.slug).or_default(), project.campaigns);
    }
}

fn merge_into(
    target: &mut HashMap<ChainType, CountedCampaigns>,
    source: HashMap<ChainType, CountedCampaigns>,
) {
    for (chain_type, counts) in source {
        target
            .entry(chain_type)
            .and_modify(|existing| {
                existing.total += counts.total;
                existing.active += counts.active;
            })
            .or_insert(counts);
    }
}
