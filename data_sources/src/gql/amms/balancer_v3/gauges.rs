use std::collections::HashMap;

use alloy::{hex::ToHexExt, primitives::Bytes};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        address::Address, amm_pool_id::AmmPoolId, positions::TokenizedVaultPosition,
        serde::SerdeF64,
    },
    utils::dehumanize_u256,
};

use crate::{
    gql::{
        PAGE_SIZE, amms::balancer_v3::BalancerV3GaugesSubgraphClient,
        balancer_v3_gauges_amm_subgraph_schema as schema,
    },
    traits::{
        Update,
        tokenized_vault::{TokenizedVaultDataSource, TokenizedVaultUpdateEvent},
    },
};

// positions at block query struct

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-gauges-amm-subgraph",
    graphql_type = "LiquidityGauge"
)]
struct WrappedGaugeId {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-gauges-amm-subgraph", graphql_type = "User")]
struct WrappedUserAddress {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-gauges-amm-subgraph",
    graphql_type = "GaugeShare"
)]
struct SubgraphGaugeShares {
    id: cynic::Id,
    gauge: WrappedGaugeId,
    user: WrappedUserAddress,
    balance: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct GaugeSharesAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: Option<String>,
    balance_gt: Option<SerdeF64>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-gauges-amm-subgraph",
    graphql_type = "Query",
    variables = "GaugeSharesAtBlockVariables"
)]
struct GaugeSharesAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { gauge_: { pool: $pool }, id_gt: $last_id, balance_gt: $balance_gt }
    )]
    gauge_shares: Vec<SubgraphGaugeShares>,
}

#[async_trait::async_trait]
impl TokenizedVaultDataSource for BalancerV3GaugesSubgraphClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>> {
        let pool_id: String = pool_id.encode_hex_with_prefix();
        let mut last_id: cynic::Id = "".into();
        let mut positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> = HashMap::new();

        loop {
            let gauge_shares = self
                .client
                .query(GaugeSharesAtBlockQuery::build(
                    GaugeSharesAtBlockVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: Some(pool_id.clone()),
                        last_id: Some(last_id.clone()),
                        balance_gt: Some(SerdeF64(0.0)),
                    },
                ))
                .await?
                .gauge_shares;

            last_id = if gauge_shares.len() < PAGE_SIZE {
                "".into()
            } else {
                gauge_shares.last().unwrap().id.clone()
            };

            for gauge_share in gauge_shares.into_iter() {
                let gauge_id: Bytes = gauge_share.gauge.id.inner().parse().with_context(|| {
                    format!(
                        "Could not parse gauge id {} to bytes",
                        gauge_share.gauge.id.inner()
                    )
                })?;

                let owner: Address = gauge_share.user.id.inner().parse().with_context(|| {
                    format!(
                        "Could not parse user address {}",
                        gauge_share.user.id.inner()
                    )
                })?;

                positions
                    .entry(gauge_id.clone())
                    .or_default()
                    .push(TokenizedVaultPosition {
                        owner,
                        shares: dehumanize_u256(gauge_share.balance.0, 18).with_context(|| {
                            format!(
                                "Could not scale shares balance {} with 18 decimals",
                                gauge_share.balance.0
                            )
                        })?,
                        vault_id: gauge_id,
                    });
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<TokenizedVaultUpdateEvent>>> {
        anyhow::bail!("Balancer v3 gauges do not support real-time events processing")
    }
}
