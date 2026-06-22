use std::collections::HashMap;

use anyhow::{Context, Result};
use cynic::QueryBuilder;
use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::graphql::SuiGraphqlClient;

use crate::{
    farms,
    gql::{ObjectKey, Owner, OwnersQuery, OwnersVariables, SuiAddress},
};

const OWNERS_CHUNK_SIZE: usize = 50;
const MAX_OWNER_DEPTH: usize = 8;

pub async fn resolve_position_owners(
    graphql: &SuiGraphqlClient,
    farms_package: Address,
    positions: &[(Address, Address)],
    at_checkpoint: Option<u64>,
) -> Result<HashMap<Address, Address>> {
    let mut by_pool: HashMap<Address, Vec<Address>> = HashMap::new();
    for (pool, position) in positions {
        by_pool.entry(*pool).or_default().push(*position);
    }

    let mut start_for: HashMap<Address, Address> = HashMap::new();
    for (pool, pool_positions) in &by_pool {
        let wrappers = match farms::staked_wrappers(graphql, farms_package, *pool, at_checkpoint).await
        {
            Ok(wrappers) => wrappers,
            Err(err) => {
                tracing::warn!("Could not read farm wrappers for pool {pool}: {err:?}");
                HashMap::new()
            }
        };
        for position in pool_positions {
            start_for.insert(*position, wrappers.get(position).copied().unwrap_or(*position));
        }
    }

    let start_ids: Vec<Address> = start_for.values().copied().collect();
    let by_start = resolve_owners(graphql, &start_ids, at_checkpoint).await?;
    Ok(start_for
        .into_iter()
        .filter_map(|(position, start)| by_start.get(&start).map(|owner| (position, *owner)))
        .collect())
}

pub async fn resolve_owners(
    graphql: &SuiGraphqlClient,
    ids: &[Address],
    at_checkpoint: Option<u64>,
) -> Result<HashMap<Address, Address>> {
    let mut owners = HashMap::new();

    let mut frontier: HashMap<Address, Vec<Address>> = HashMap::new();
    for id in ids {
        frontier.entry(*id).or_default().push(*id);
    }

    for _ in 0..MAX_OWNER_DEPTH {
        if frontier.is_empty() {
            break;
        }
        let current_ids: Vec<Address> = frontier.keys().copied().collect();
        let mut next: HashMap<Address, Vec<Address>> = HashMap::new();
        for chunk in current_ids.chunks(OWNERS_CHUNK_SIZE) {
            let keys = chunk
                .iter()
                .map(|id| ObjectKey {
                    address: SuiAddress(id.to_string()),
                    at_checkpoint,
                    root_version: None,
                    version: None,
                })
                .collect();
            let data = graphql
                .run(OwnersQuery::build(OwnersVariables { keys }))
                .await?;
            for object in data.multi_get_objects.into_iter().flatten() {
                let current: Address = object
                    .address
                    .0
                    .parse()
                    .context("Could not parse object id from owner query")?;
                let Some(positions) = frontier.get(&current).cloned() else {
                    continue;
                };
                match object.owner.as_ref().map(owner_target) {
                    Some(OwnerTarget::Object(parent)) => {
                        for position in &positions {
                            owners.insert(*position, parent);
                        }
                        next.entry(parent).or_default().extend(positions);
                    }
                    Some(OwnerTarget::Address(owner)) => {
                        for position in positions {
                            owners.insert(position, owner);
                        }
                    }
                    Some(OwnerTarget::Held) | None => {
                        for position in positions {
                            owners.insert(position, current);
                        }
                    }
                }
            }
        }
        frontier = next;
    }

    Ok(owners)
}

enum OwnerTarget {
    Address(Address),
    Object(Address),
    Held,
}

fn owner_target(owner: &Owner) -> OwnerTarget {
    let parse = |address: &Option<crate::gql::OwnerAddress>| {
        address.as_ref().and_then(|a| a.address.0.parse().ok())
    };
    match owner {
        Owner::AddressOwner(owner) => {
            parse(&owner.address).map_or(OwnerTarget::Held, OwnerTarget::Address)
        }
        Owner::ConsensusAddressOwner(owner) => {
            parse(&owner.address).map_or(OwnerTarget::Held, OwnerTarget::Address)
        }
        Owner::ObjectOwner(owner) => {
            parse(&owner.address).map_or(OwnerTarget::Held, OwnerTarget::Object)
        }
        Owner::Unknown => OwnerTarget::Held,
    }
}
