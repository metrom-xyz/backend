use anyhow::Context;
use metrom_commons::types::chain_type::ChainType;
use serde::Serialize;
use utoipa::ToSchema;

use crate::db::Db;

#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Contrast {
    pub light: String,
    pub dark: String,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Branding {
    pub main: String,
    pub light: String,
    pub contrast: Contrast,
    pub icon_background: String,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Article {
    pub title: String,
    pub href: String,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Intro {
    pub articles: Vec<Article>,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMetadata {
    /// The project's slug.
    pub slug: String,
    /// The project's kind (e.g. `generic-protocol`, `points-tracking`, `chain`).
    pub kind: String,
    /// The project's display name.
    pub name: String,
    /// The project's category tags (e.g. `["Lending"]`).
    pub types: Vec<String>,
    /// The project's description.
    pub description: String,
    /// The project's website URL.
    pub url: String,
    /// URL of the project's icon.
    pub icon_url: String,
    /// URL of the project's illustration.
    pub illustration_url: String,
    /// The project's branding colors.
    pub branding: Branding,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Editorial intro for the project, if any.
    pub intro: Option<Intro>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Whether the project has a leaderboard.
    pub leaderboard: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The associated campaign id (liquidity-deal projects).
    pub campaign_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The chain type (chain projects).
    pub chain_type: Option<ChainType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The chain id (chain projects).
    pub chain_id: Option<i32>,
}

impl Db {
    /// The full curated project registry, keyed by slug, with editorial intro
    /// articles attached.
    pub async fn list_project_metadata(&self) -> anyhow::Result<Vec<ProjectMetadata>> {
        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT
                    p.slug,
                    p.kind,
                    p.name,
                    p.types,
                    p.description,
                    p.url,
                    p.icon_url,
                    p.illustration_url,
                    p.branding_main,
                    p.branding_light,
                    p.branding_contrast_light,
                    p.branding_contrast_dark,
                    p.branding_icon_background,
                    p.leaderboard,
                    p.campaign_id,
                    p.chain_type,
                    p.chain_id,
                    a.title,
                    a.href
                FROM protocols p
                    LEFT JOIN protocol_articles a ON a.protocol_slug = p.slug
                ORDER BY p.slug, a.position",
                &[],
            )
            .await
            .context("Could not fetch project registry")?;

        // rows are ordered by slug, so each protocol's article rows are contiguous
        let mut out: Vec<ProjectMetadata> = Vec::new();
        for row in rows {
            let slug: String = row.try_get("slug")?;
            if out.last().is_none_or(|last| last.slug != slug) {
                out.push(ProjectMetadata {
                    slug,
                    kind: row.try_get("kind")?,
                    name: row.try_get("name")?,
                    types: row.try_get("types")?,
                    description: row.try_get("description")?,
                    url: row.try_get("url")?,
                    icon_url: row.try_get("icon_url")?,
                    illustration_url: row.try_get("illustration_url")?,
                    branding: Branding {
                        main: row.try_get("branding_main")?,
                        light: row.try_get("branding_light")?,
                        contrast: Contrast {
                            light: row.try_get("branding_contrast_light")?,
                            dark: row.try_get("branding_contrast_dark")?,
                        },
                        icon_background: row.try_get("branding_icon_background")?,
                    },
                    intro: None,
                    leaderboard: row.try_get("leaderboard")?,
                    campaign_id: row.try_get("campaign_id")?,
                    chain_type: row.try_get("chain_type")?,
                    chain_id: row.try_get("chain_id")?,
                });
            }

            if let Some(title) = row.try_get::<_, Option<String>>("title")? {
                out.last_mut()
                    .unwrap()
                    .intro
                    .get_or_insert_with(|| Intro { articles: vec![] })
                    .articles
                    .push(Article {
                        title,
                        href: row.try_get("href")?,
                    });
            }
        }

        Ok(out)
    }
}
