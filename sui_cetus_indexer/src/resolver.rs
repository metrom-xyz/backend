use std::{sync::Arc, time::Duration};

use anyhow::Result;
use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::graphql::SuiGraphqlClient;
use tokio::time::sleep;

use crate::{db::Db, owners::resolve_position_owners};

pub struct OwnerResolver {
    chain_id: i32,
    cetus_farms_package_id: Address,
    db: Db,
    graphql: Arc<SuiGraphqlClient>,
    interval: Duration,
    activation_lead: Duration,
    campaign_cooldown: Duration,
}

impl OwnerResolver {
    pub fn new(
        chain_id: i32,
        cetus_farms_package_id: Address,
        db: Db,
        graphql: Arc<SuiGraphqlClient>,
        interval: Duration,
        activation_lead: Duration,
        campaign_cooldown: Duration,
    ) -> Self {
        Self {
            chain_id,
            cetus_farms_package_id,
            db,
            graphql,
            interval,
            activation_lead,
            campaign_cooldown,
        }
    }

    pub async fn run(self) -> Result<()> {
        tracing::info!(
            "Owner resolver started; refreshing every {}s",
            self.interval.as_secs()
        );
        loop {
            if let Err(err) = self.refresh().await {
                tracing::error!("Owner refresh failed: {err:?}");
            }
            sleep(self.interval).await;
        }
    }

    async fn refresh(&self) -> Result<()> {
        let positions = self
            .db
            .resolvable_positions(
                self.chain_id,
                self.activation_lead.as_secs_f64(),
                self.campaign_cooldown.as_secs_f64(),
            )
            .await?;
        if positions.is_empty() {
            tracing::info!("Owner refresh: no positions in an active window");
            return Ok(());
        }

        let pairs: Vec<(Address, Address)> = positions
            .iter()
            .map(|position| (position.pool_id, position.id))
            .collect();
        let owners =
            resolve_position_owners(&self.graphql, self.cetus_farms_package_id, &pairs, None)
                .await?;

        let mut changed = 0;
        for position in &positions {
            let Some(&owner) = owners.get(&position.id) else {
                continue;
            };
            if position.owner != Some(owner) {
                self.db
                    .set_position_owner(self.chain_id, position.pool_id, position.id, owner)
                    .await?;
                changed += 1;
            }
        }
        tracing::info!(
            "Owner refresh: checked {} position(s), updated {changed}",
            positions.len()
        );

        Ok(())
    }
}
