use std::collections::HashSet;

use anyhow::Context;
use metrom_commons::types::{address::Address, chain_type::ChainType};

use crate::db::Db;

pub struct UnresolvedClassifiableTarget {
    pub campaign_chain_type: ChainType,
    pub campaign_chain_id: i32,
    pub campaign_id: Vec<u8>,
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub asset: Address,
    pub fallback_slug: Option<String>,
}

impl Db {
    pub async fn resolve_intrinsic_protocols(&self) -> anyhow::Result<u64> {
        self.metronome
            .get()
            .await?
            .execute(
                "UPDATE campaign_targets
                SET protocol_slug = COALESCE(body->>'dex', body->>'brand'),
                    protocol_resolved = TRUE
                WHERE protocol_resolved = FALSE
                    AND body->>'type' NOT IN ('hold-fungible-asset', 'erc4626-vault')",
                &[],
            )
            .await
            .context("Could not resolve intrinsic campaign protocols")
    }

    pub async fn get_unresolved_classifiable_targets(
        &self,
    ) -> anyhow::Result<Vec<UnresolvedClassifiableTarget>> {
        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT
                    campaign_chain_type,
                    campaign_chain_id,
                    campaign_id,
                    chain_type,
                    chain_id,
                    COALESCE(body->>'asset', body->>'vault') AS asset,
                    body->>'brand' AS fallback_slug
                FROM campaign_targets
                WHERE protocol_resolved = FALSE
                    AND body->>'type' IN ('hold-fungible-asset', 'erc4626-vault')",
                &[],
            )
            .await
            .context("Could not fetch unresolved classifiable targets")?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let asset: String = row.try_get("asset")?;
            out.push(UnresolvedClassifiableTarget {
                campaign_chain_type: row.try_get("campaign_chain_type")?,
                campaign_chain_id: row.try_get("campaign_chain_id")?,
                campaign_id: row.try_get("campaign_id")?,
                chain_type: row.try_get("chain_type")?,
                chain_id: row.try_get("chain_id")?,
                asset: asset.parse().with_context(|| {
                    format!("Could not parse classifiable asset address {asset}")
                })?,
                fallback_slug: row.try_get("fallback_slug")?,
            });
        }
        Ok(out)
    }

    pub async fn set_target_protocols(
        &self,
        resolved: Vec<(UnresolvedClassifiableTarget, Option<String>)>,
    ) -> anyhow::Result<()> {
        #[derive(Default)]
        struct ProtocolUpdateParams {
            campaign_chain_types: Vec<ChainType>,
            campaign_chain_ids: Vec<i32>,
            campaign_ids: Vec<Vec<u8>>,
            slugs: Vec<Option<String>>,
        }

        let mut params = ProtocolUpdateParams::default();
        for (target, slug) in resolved {
            params.campaign_chain_types.push(target.campaign_chain_type);
            params.campaign_chain_ids.push(target.campaign_chain_id);
            params.campaign_ids.push(target.campaign_id);
            params.slugs.push(slug);
        }

        self.metronome
            .get()
            .await?
            .execute(
                "UPDATE campaign_targets ct
                SET protocol_slug = u.slug, protocol_resolved = TRUE
                FROM UNNEST($1::VARCHAR[], $2::INTEGER[], $3::BYTEA[], $4::TEXT[])
                    AS u(campaign_chain_type, campaign_chain_id, campaign_id, slug)
                WHERE ct.campaign_chain_type = u.campaign_chain_type
                    AND ct.campaign_chain_id = u.campaign_chain_id
                    AND ct.campaign_id = u.campaign_id",
                &[
                    &params.campaign_chain_types,
                    &params.campaign_chain_ids,
                    &params.campaign_ids,
                    &params.slugs,
                ],
            )
            .await
            .context("Could not set fungible asset campaign protocols")?;
        Ok(())
    }

    pub async fn list_protocols(&self) -> anyhow::Result<HashSet<String>> {
        let mut protocols = HashSet::new();

        let metronome_rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT DISTINCT protocol_slug FROM campaign_targets WHERE protocol_slug IS NOT NULL",
                &[],
            )
            .await
            .context("Could not list metronome campaign protocols")?;
        for row in metronome_rows {
            protocols.insert(row.try_get::<_, String>("protocol_slug")?);
        }

        let points_rows = self
            .points_distributor
            .get()
            .await?
            .query_typed("SELECT DISTINCT brand FROM campaigns", &[])
            .await
            .context("Could not list points distributor campaign protocols")?;
        for row in points_rows {
            protocols.insert(row.try_get::<_, String>("brand")?);
        }

        Ok(protocols)
    }
}
