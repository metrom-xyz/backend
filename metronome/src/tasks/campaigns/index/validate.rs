use std::{collections::HashMap, sync::Arc};

use metrom_commons::types::{Address, Blacklist, Campaign, Pool, Reward, Whitelist};
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};

use crate::{
    s3::FetchSpecificationError,
    types::{
        IndexedCampaign, IndexedSubgraphCampaign, ValidateSpecificationError,
        ValidatedSpecification,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client, subgraph::AmmSubgraphClient};

#[tracing::instrument(skip_all)]
pub async fn validate(
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexedCampaign {
    tracing::info!(
        "Validating specification with key {} for campaign with id {}",
        indexed_campaign.specification,
        indexed_campaign.id
    );

    let amm = match resolve_amm(amm_subgraph_clients, &indexed_campaign).await {
        Ok(amm) => amm,
        Err(err) => {
            tracing::error!(
                error = ?err,
                "Could not resolve AMM for campaign with id {}, marking it as invalid",
                indexed_campaign.id
            );
            return mark_indexed_campaign_invalid(indexed_campaign);
        }
    };

    let mut whitelist = None;
    let mut blacklist = None;

    if !indexed_campaign.specification.is_zero() {
        match resolve_specification(s3, &indexed_campaign).await {
            Ok(resolved_specification) => {
                if let Some(list) = resolved_specification.whitelist {
                    whitelist = Some(Whitelist {
                        campaign_id: indexed_campaign.id,
                        list: list.into_iter().collect::<Vec<Address>>(),
                    });
                }

                if let Some(list) = resolved_specification.blacklist {
                    blacklist = Some(Blacklist {
                        campaign_id: indexed_campaign.id,
                        list: list.into_iter().collect::<Vec<Address>>(),
                    });
                }
            }
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "The campaign with id {} has an invalid specification, marking it as invalid",
                    indexed_campaign.id
                );
                return mark_indexed_campaign_invalid(indexed_campaign);
            }
        };

        if let Err(err) = data_manager_client
            .persist_hash(indexed_campaign.specification)
            .await
        {
            tracing::error!(error = ?err, "An error occurred while trying to persist the specification {} for campaign {}: the processing will continue, but address immediately", indexed_campaign.specification, indexed_campaign.id);
        }
    }

    IndexedCampaign {
        campaign: Campaign {
            id: indexed_campaign.id,
            from: indexed_campaign.from,
            to: indexed_campaign.to,
            valid: true,
            created_at: indexed_campaign.created_at,
            updated_at: None,
            snapshotted_at: None,
        },
        pool: Pool {
            campaign_id: indexed_campaign.id,
            address: indexed_campaign.pool_address,
            amm,
            tick: None,
        },
        rewards: indexed_campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                campaign_id: indexed_campaign.id,
                token: reward.token,
                amount: reward.amount,
            })
            .collect(),
        whitelist,
        blacklist,
    }
}

#[derive(Error, Debug)]
pub enum ResolveSpecificationError {
    #[error("Could not fetch specification from S3")]
    Fetch(#[source] FetchSpecificationError),
    #[error("The campaign's specification is invalid")]
    Validate(#[source] ValidateSpecificationError),
}

async fn resolve_specification(
    s3: Arc<S3Client>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<ValidatedSpecification, ResolveSpecificationError> {
    s3.fetch_specification(indexed_campaign.specification)
        .await
        .map_err(ResolveSpecificationError::Fetch)?
        .validate()
        .map_err(ResolveSpecificationError::Validate)
}

#[derive(Error, Debug)]
pub enum ResolveAmmError {
    #[error("Error while checking AMM ownership of pool {0}")]
    FetchOwnsPool(Address, #[source] JoinError),
    #[error("No subgraph client available for pool 0x{0}")]
    Resolve(Address),
}

async fn resolve_amm(
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<String, ResolveAmmError> {
    let mut join_set = JoinSet::new();
    for (amm, amm_subgraph_client) in amm_subgraph_clients.iter() {
        let amm = amm.clone();
        let amm_subgraph_client = amm_subgraph_client.clone();
        let pool_address = indexed_campaign.pool_address;
        join_set.spawn(async move {
            amm_subgraph_client
                .fetch_owns_pool(&pool_address)
                .await
                .ok()
                .map(|owned| if owned { Some(amm) } else { None })
        });
    }

    while let Some(join_result) = join_set.join_next().await {
        let res = join_result
            .map_err(|err| ResolveAmmError::FetchOwnsPool(indexed_campaign.pool_address, err))?;

        if let Some(Some(amm)) = res {
            return Ok(amm.clone());
        }
    }

    Err(ResolveAmmError::Resolve(indexed_campaign.pool_address))
}

fn mark_indexed_campaign_invalid(campaign: IndexedSubgraphCampaign) -> IndexedCampaign {
    IndexedCampaign {
        campaign: Campaign {
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            valid: false,
            created_at: campaign.created_at,
            updated_at: None,
            snapshotted_at: None,
        },
        pool: Pool {
            campaign_id: campaign.id,
            address: campaign.pool_address,
            amm: "n/a".into(),
            tick: None,
        },
        rewards: campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                campaign_id: campaign.id,
                token: reward.token,
                amount: reward.amount.clone(),
            })
            .collect(),
        whitelist: None,
        blacklist: None,
    }
}
