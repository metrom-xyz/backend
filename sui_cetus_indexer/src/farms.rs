use std::collections::HashMap;

use anyhow::Result;
use cynic::QueryBuilder;
use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::graphql::SuiGraphqlClient;

use crate::gql::{
    FarmDynamicFieldValue, FarmPoolsQuery, FarmPoolsVariables, FarmPositionsQuery, ObjectFilter,
    OwnerKind, PositionsVariables, SuiAddress,
};

const POOL_MODULE_TYPE: &str = "::pool::Pool";

pub async fn staked_wrappers(
    graphql: &SuiGraphqlClient,
    farms_package: Address,
    clmm_pool: Address,
    at_checkpoint: Option<u64>,
) -> Result<HashMap<Address, Address>> {
    let Some(table) = farm_positions_table(graphql, farms_package, clmm_pool).await? else {
        return Ok(HashMap::new());
    };

    let mut wrappers = HashMap::new();
    let mut cursor = None;
    loop {
        let data = graphql
            .run(FarmPositionsQuery::build(PositionsVariables {
                table: Some(SuiAddress(table.to_string())),
                checkpoint: at_checkpoint,
                cursor: cursor.clone(),
            }))
            .await?;
        let Some(connection) = data.address.and_then(|address| address.dynamic_fields) else {
            break;
        };
        for node in connection.nodes {
            let Some(FarmDynamicFieldValue::MoveValue(move_value)) = node.value else {
                continue;
            };
            if let Some(node) = move_value.json {
                wrappers.insert(node.value.clmm_position_id, node.value.id);
            }
        }
        if connection.page_info.has_next_page {
            cursor = connection.page_info.end_cursor;
        } else {
            break;
        }
    }
    Ok(wrappers)
}

async fn farm_positions_table(
    graphql: &SuiGraphqlClient,
    farms_package: Address,
    clmm_pool: Address,
) -> Result<Option<Address>> {
    let pool_type = format!("{farms_package}{POOL_MODULE_TYPE}");
    let mut cursor = None;
    loop {
        let data = graphql
            .run(FarmPoolsQuery::build(FarmPoolsVariables {
                filter: ObjectFilter {
                    owner: None,
                    owner_kind: Some(OwnerKind::Shared),
                    type_: Some(pool_type.clone()),
                },
                cursor: cursor.clone(),
            }))
            .await?;
        let Some(connection) = data.objects else {
            break;
        };
        for object in connection.nodes {
            if let Some(contents) = object
                .as_move_object
                .and_then(|move_object| move_object.contents)
                .and_then(|move_value| move_value.json)
            {
                if contents.clmm_pool_id == clmm_pool {
                    return Ok(Some(contents.positions.id));
                }
            }
        }
        if connection.page_info.has_next_page {
            cursor = connection.page_info.end_cursor;
        } else {
            break;
        }
    }
    Ok(None)
}
