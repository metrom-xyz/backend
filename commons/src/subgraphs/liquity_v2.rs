use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256, utils::format_units},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        SerdeAddress, SerdeBytes, SerdeI256, SerdeU256, liquity_v2_subgraph_schema as schema,
    },
    types::{
        address::Address,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        updates::{LiquityV2MintedDebtUpdateEvent, LiquityV2StabilityPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::SortableUpdate;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct MintedDebtTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
    minted_debt: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "MintedDebtChange")]
struct MintedDebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove_id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "TroveTransfer")]
struct TroveTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    trove_id: SerdeBytes,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPoolPosition")]
struct StabilityPoolPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "StabilityPoolDebtChange"
)]
struct StabilityPoolDebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position_id: SerdeBytes,
    owner: SerdeAddress,
    delta: SerdeI256,
}

// minted debt troves at block by collateral query structs

#[derive(QueryVariables, Debug)]
struct MintedDebtTrovesByCollateralVariables {
    block: i32,
    page_size: i32,
    minted_debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "MintedDebtTrovesByCollateralVariables"
)]
struct MintedDebtTrovesByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $minted_debt_gt, collateral: $collateral }
    )]
    troves: Vec<MintedDebtTrove>,
}

// minted debt updates in range by collateral query structs

#[derive(QueryVariables, Debug)]
struct MintedDebtChangesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_minted_debt_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "MintedDebtChangesInRangeByCollateralVariables"
)]
struct MintedDebtChangesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_minted_debt_change_id,
            collateral: $collateral,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    minted_debt_changes: Vec<MintedDebtChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_trove_transfer_id,
            collateral: $collateral,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    trove_transfers: Vec<TroveTransfer>,
}

// stability pool positions at block by collateral query structs

#[derive(QueryVariables, Debug)]
struct StabilityPoolPositionsByCollateralVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolPositionsByCollateralVariables"
)]
struct StabilityPoolPositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt, collateral: $collateral }
    )]
    stability_pool_positions: Vec<StabilityPoolPosition>,
}

// debt updates in range by collateral query structs

#[derive(QueryVariables, Debug)]
struct StabilityPoolDebtUpdatesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolDebtUpdatesInRangeByCollateralVariables"
)]
struct StabilityPoolDebtUpdatesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            collateral: $collateral,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    stability_pool_debt_changes: Vec<StabilityPoolDebtChange>,
}

// collaterals query struct

#[derive(Debug)]
pub struct PartiallyResolvedLiquityV2Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateral {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: SerdeU256,
    tvl: SerdeU256,
    minted_debt: SerdeU256,
    stability_pool_debt: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct CollateralsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsQueryVariables"
)]
struct CollateralsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    collaterals: Vec<SubgraphCollateral>,
}

#[derive(QueryVariables, Debug)]
struct CollateralsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    id_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsByAddressQueryVariables"
)]
struct CollateralsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $id_in })]
    collaterals: Vec<SubgraphCollateral>,
}

pub struct LiquityV2SubgraphClient {
    pub brand: String,
    client: SubgraphClient,
    page_size: usize,
}

impl LiquityV2SubgraphClient {
    pub fn new(
        brand: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            brand,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }

    pub async fn fetch_minted_debt_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .client
                .query(MintedDebtTrovesByCollateralQuery::build(
                    MintedDebtTrovesByCollateralVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        last_id: Some(last_id.into()),
                        minted_debt_gt: Some(U256::ZERO.into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?
                .troves;

            last_id = if subgraph_positions.len() < self.page_size {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(BaseWeightedPosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    weight: subgraph_position.minted_debt.0,
                    tokenized_vault_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    pub async fn fetch_minted_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>> {
        if to <= from {
            return Err(anyhow::anyhow!(
                "Invalid range given: to ({to}) is before or same as from ({from})"
            ));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let page_size = self.page_size / 2;

        let mut last_minted_debt_change_id = Bytes::new();
        let mut last_trove_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(MintedDebtChangesInRangeByCollateralQuery::build(
                    MintedDebtChangesInRangeByCollateralVariables {
                        from,
                        to,
                        page_size: page_size as i32,
                        last_minted_debt_change_id: Some(last_minted_debt_change_id.clone().into()),
                        last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?;

            let minted_debt_changes = response.minted_debt_changes;
            let trove_transfers = response.trove_transfers;

            if let Some(last) = minted_debt_changes.last() {
                last_minted_debt_change_id = last.id.0.clone();
            }
            if let Some(last) = trove_transfers.last() {
                last_trove_transfer_id = last.id.0.clone();
            }

            let should_break =
                minted_debt_changes.len() < page_size && trove_transfers.len() < page_size;

            for minted_debt_change in minted_debt_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    minted_debt_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(minted_debt_change.timestamp.0)?,
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: minted_debt_change.trove_id.0,
                            owner: minted_debt_change.owner.0,
                            delta: minted_debt_change.delta.0,
                        },
                    },
                )?);
            }

            for trove_transfer in trove_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    trove_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(trove_transfer.timestamp.0)?,
                        event: LiquityV2MintedDebtUpdateEvent::TroveTransfer {
                            position_id: trove_transfer.trove_id.0,
                            to: trove_transfer.to.0,
                        },
                    },
                )?);
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }

    pub async fn fetch_stability_pool_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .client
                .query(StabilityPoolPositionsByCollateralQuery::build(
                    StabilityPoolPositionsByCollateralVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        last_id: Some(last_id.into()),
                        tvl_gt: Some(U256::ZERO.into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?
                .stability_pool_positions;

            last_id = if subgraph_positions.len() < self.page_size {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(BaseWeightedPosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    weight: subgraph_position.tvl.0,
                    tokenized_vault_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    pub async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>> {
        if to <= from {
            return Err(anyhow::anyhow!(
                "Invalid range given: to ({to}) is before or same as from ({from})"
            ));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let stability_pool_debt_changes = self
                .client
                .query(StabilityPoolDebtUpdatesInRangeByCollateralQuery::build(
                    StabilityPoolDebtUpdatesInRangeByCollateralVariables {
                        from,
                        to,
                        page_size: self.page_size as i32,
                        last_id: Some(last_id.clone().into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?
                .stability_pool_debt_changes;

            last_id = if stability_pool_debt_changes.len() < self.page_size {
                Bytes::new()
            } else {
                stability_pool_debt_changes.last().unwrap().id.0.clone()
            };

            for stability_pool_debt_change in stability_pool_debt_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    stability_pool_debt_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(stability_pool_debt_change.timestamp.0)?,
                        event: LiquityV2StabilityPoolUpdateEvent {
                            position_id: stability_pool_debt_change.position_id.0,
                            owner: stability_pool_debt_change.owner.0,
                            delta: stability_pool_debt_change.delta.0,
                        },
                    },
                )?);
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }

    pub async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, PartiallyResolvedLiquityV2Collateral>> {
        let mut collaterals = HashMap::new();
        let mut last_id = Address::ZERO;

        let id_in: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        loop {
            let subgraph_collaterals = if id_in.is_empty() {
                self.client
                    .query(CollateralsQuery::build(CollateralsQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_id: Some(last_id.into()),
                    }))
                    .await?
                    .collaterals
            } else {
                self.client
                    .query(CollateralsByAddressQuery::build(
                        CollateralsByAddressQueryVariables {
                            page_size: Some(self.page_size as i32),
                            last_id: Some(last_id.into()),
                            id_in: Some(id_in.clone()),
                        },
                    ))
                    .await?
                    .collaterals
            };

            last_id = if subgraph_collaterals.len() < self.page_size {
                Address::ZERO
            } else {
                subgraph_collaterals.last().unwrap().id.0
            };

            for subgraph_collateral in subgraph_collaterals.into_iter() {
                let decimals = subgraph_collateral.decimals.0.try_into()?;

                let parsed_minted_debt: f64 =
                    format_units(subgraph_collateral.minted_debt.0, 18)?.parse()?;

                let parsed_stability_pool_debt: f64 =
                    format_units(subgraph_collateral.stability_pool_debt.0, 18)?.parse()?;

                collaterals.insert(
                    subgraph_collateral.id.0,
                    PartiallyResolvedLiquityV2Collateral {
                        symbol: subgraph_collateral.symbol,
                        name: subgraph_collateral.name,
                        decimals,
                        tvl: subgraph_collateral.tvl.0,
                        minted_debt: parsed_minted_debt,
                        stability_pool_debt: parsed_stability_pool_debt,
                    },
                );
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok(collaterals)
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use alloy::primitives::I256;
    use chrono::Utc;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    use super::*;

    #[tokio::test]
    async fn test_minted_debt_updates_sorting() {
        let mock_server = MockServer::start().await;

        // in the following response we don't care about the transaction timestamp,
        // since the ordering is exclusively done by event id
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "mintedDebtChanges": [
                            {
                                "id": "0x00923f75000000000c",
                                "timestamp": "1751865705",
                                "delta": "25036217168471512889383",
                                "troveId": "0x4200000000000000000000000000000000000006ca2426672fdbd34b4d99fe0f4fb73848bfdf53238414368d590141c860638d31",
                                "owner": "0x832fdd7d994ebac6fd3c3e99046d7da59a302973"
                            },
                            {
                                "id": "0x009486db0000000003",
                                "timestamp": "1752164405",
                                "delta": "-25036217168471512889383",
                                "troveId": "0x4200000000000000000000000000000000000006ca2426672fdbd34b4d99fe0f4fb73848bfdf53238414368d590141c860638d31",
                                "owner": "0x832fdd7d994ebac6fd3c3e99046d7da59a302973"
                            },
                        ],
                        "troveTransfers": []
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = LiquityV2SubgraphClient::new(
            "foo".into(),
            mock_server.uri(),
            Duration::from_secs(2),
            5,
            100,
        )
        .unwrap()
        .fetch_minted_debt_updates_in_range(
            Utc::now().naive_utc(),
            Utc::now().naive_utc(),
            Address::ZERO,
        )
        .await
        .unwrap();

        assert_eq!(updates.len(), 2);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            LiquityV2MintedDebtUpdateEvent::DebtChange { position_id, owner, delta }
                if position_id == "0x4200000000000000000000000000000000000006ca2426672fdbd34b4d99fe0f4fb73848bfdf53238414368d590141c860638d31".parse::<Bytes>().unwrap() &&
                    owner == "0x832fdd7d994ebac6fd3c3e99046d7da59a302973".parse::<Address>().unwrap() &&
                    delta == "25036217168471512889383".parse::<I256>().unwrap()

        ));
        assert!(matches!(
            updates.next().unwrap().event,
            LiquityV2MintedDebtUpdateEvent::DebtChange { position_id, owner, delta }
                if position_id == "0x4200000000000000000000000000000000000006ca2426672fdbd34b4d99fe0f4fb73848bfdf53238414368d590141c860638d31".parse::<Bytes>().unwrap() &&
                    owner == "0x832fdd7d994ebac6fd3c3e99046d7da59a302973".parse::<Address>().unwrap() &&
                    delta == "-25036217168471512889383".parse::<I256>().unwrap()

        ));
    }

    #[tokio::test]
    async fn test_minted_debt_updates_sorting_unsorted_ids() {
        let mock_server = MockServer::start().await;

        // in the following response we don't care about the transaction timestamp,
        // since the ordering is exclusively done by event id
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "mintedDebtChanges": [
                            {
                                "id": "0x00866cfb0000000003",
                                "timestamp": "1750316149",
                                "delta": "-523986349615168311392",
                                "troveId": "0x42000000000000000000000000000000000000060c9f696099b5098cbed0719e8a377050aa3444d0675fdf07ac4892a1cd694047",
                                "owner": "0xa7f74ae7c467764b63574369377d1b34b193a8ed"
                            },
                            {
                                "id": "0x710a9e000000000c",
                                "timestamp": "1747513275",
                                "delta": "500000000000000000000",
                                "troveId": "0x42000000000000000000000000000000000000060c9f696099b5098cbed0719e8a377050aa3444d0675fdf07ac4892a1cd694047",
                                "owner": "0xa7f74ae7c467764b63574369377d1b34b193a8ed"
                            },
                        ],
                        "troveTransfers": []
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = LiquityV2SubgraphClient::new(
            "foo".into(),
            mock_server.uri(),
            Duration::from_secs(2),
            5,
            100,
        )
        .unwrap()
        .fetch_minted_debt_updates_in_range(
            Utc::now().naive_utc(),
            Utc::now().naive_utc(),
            Address::ZERO,
        )
        .await
        .unwrap();

        assert_eq!(updates.len(), 2);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            LiquityV2MintedDebtUpdateEvent::DebtChange { delta, .. }
                if delta == "500000000000000000000".parse::<I256>().unwrap()

        ));
        assert!(matches!(
            updates.next().unwrap().event,
            LiquityV2MintedDebtUpdateEvent::DebtChange { delta, .. }
                if delta == "-523986349615168311392".parse::<I256>().unwrap()

        ));
    }
}
