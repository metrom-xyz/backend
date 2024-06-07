use std::sync::Arc;

use metrom_commons::types::{
    Address, BlacklistedAccount, Campaign, Pool, Reward, WhitelistedAccount,
};
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};

use crate::{
    data_manager::DataManager,
    s3::{FetchSpecificationError, S3},
    subgraph::AmmSubgraphOps,
    types::{
        IndexedCampaign, IndexedSubgraphCampaign, ValidateSpecificationError,
        ValidatedSpecification,
    },
};

#[tracing::instrument(skip_all)]
pub async fn validate<S: S3, DM: DataManager, A: AmmSubgraphOps>(
    s3: Arc<S>,
    data_manager_client: Arc<DM>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexedCampaign {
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

    let mut whitelist = vec![];
    let mut blacklist = vec![];

    if !indexed_campaign.specification.is_zero() {
        match resolve_specification(s3, &indexed_campaign).await {
            Ok(resolved_specification) => {
                if let Some(whitelist_set) = resolved_specification.whitelist {
                    whitelist.extend(whitelist_set.into_iter());
                }

                if let Some(blacklist_set) = resolved_specification.blacklist {
                    blacklist.extend(blacklist_set.into_iter());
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
            tracing::error!(error = ?err, "An error occurred while trying to persist the specification {} for campaign {}, address immediately", indexed_campaign.specification, indexed_campaign.id);
        }
    }

    IndexedCampaign {
        campaign: Campaign {
            chain_id: indexed_campaign.chain_id.clone(),
            id: indexed_campaign.id,
            from: indexed_campaign.from,
            to: indexed_campaign.to,
            valid: true,
            updated_at: None,
            snapshotted_at: None,
        },
        pool: Pool {
            campaign_chain_id: indexed_campaign.chain_id.clone(),
            campaign_id: indexed_campaign.id.clone(),
            address: indexed_campaign.pool_address,
            amm,
            tick: None,
        },
        rewards: indexed_campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                chain_id: indexed_campaign.chain_id.clone(),
                campaign_id: indexed_campaign.id.clone(),
                token: reward.token,
                amount: reward.amount,
            })
            .collect(),
        whitelisted_accounts: whitelist
            .into_iter()
            .map(|address| WhitelistedAccount {
                chain_id: indexed_campaign.chain_id.clone(),
                campaign_id: indexed_campaign.id.clone(),
                address,
            })
            .collect(),
        blacklisted_accounts: blacklist
            .into_iter()
            .map(|address| BlacklistedAccount {
                chain_id: indexed_campaign.chain_id.clone(),
                campaign_id: indexed_campaign.id.clone(),
                address,
            })
            .collect(),
    }
}

#[derive(Error, Debug)]
pub enum ResolveSpecificationError {
    #[error("Could not fetch specification from S3")]
    Fetch(#[source] FetchSpecificationError),
    #[error("The campaign's specification is invalid")]
    Validate(#[source] ValidateSpecificationError),
}

#[tracing::instrument(skip_all)]
async fn resolve_specification<S: S3>(
    s3: Arc<S>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<ValidatedSpecification, ResolveSpecificationError> {
    let specification = s3
        .fetch_specification(indexed_campaign.specification)
        .await
        .map_err(ResolveSpecificationError::Fetch)?;
    specification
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

#[tracing::instrument(skip_all)]
async fn resolve_amm<A: AmmSubgraphOps>(
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<String, ResolveAmmError> {
    let mut join_set = JoinSet::new();
    for subgraph_client in amm_subgraph_clients.iter() {
        if subgraph_client.chain_id() != indexed_campaign.chain_id {
            continue;
        }
        let subgraph_client = subgraph_client.clone();
        let pool_address = indexed_campaign.pool_address;
        join_set.spawn(async move {
            subgraph_client
                .fetch_owns_pool(&pool_address)
                .await
                .ok()
                .map(|owned| {
                    if owned {
                        Some(subgraph_client.amm())
                    } else {
                        None
                    }
                })
        });
    }

    while let Some(join_result) = join_set.join_next().await {
        let res = join_result
            .map_err(|err| ResolveAmmError::FetchOwnsPool(indexed_campaign.pool_address, err))?;

        if let Some(Some(amm)) = res {
            return Ok(amm);
        }
    }

    Err(ResolveAmmError::Resolve(indexed_campaign.pool_address))
}

fn mark_indexed_campaign_invalid(campaign: IndexedSubgraphCampaign) -> IndexedCampaign {
    IndexedCampaign {
        campaign: Campaign {
            chain_id: campaign.chain_id.clone(),
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            valid: false,
            updated_at: None,
            snapshotted_at: None,
        },
        pool: Pool {
            campaign_chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id,
            address: campaign.pool_address,
            amm: "n/a".into(),
            tick: None,
        },
        rewards: campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                chain_id: campaign.chain_id.clone(),
                campaign_id: campaign.id,
                token: reward.token,
                amount: reward.amount.clone(),
            })
            .collect(),
        whitelisted_accounts: vec![],
        blacklisted_accounts: vec![],
    }
}
