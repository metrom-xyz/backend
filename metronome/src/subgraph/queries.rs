use graphql_client::GraphQLQuery;

type BigInt = metrom_commons::types::BigInt;
type Bytes = metrom_commons::types::Bytes;

// AMM subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/amm-subgraph/schema.json",
    query_path = "graphql/amm-subgraph/pool-id.gql"
)]
pub struct PoolId;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/amm-subgraph/schema.json",
    query_path = "graphql/amm-subgraph/pool-tick-at-block.gql"
)]
pub struct PoolTickAtBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/amm-subgraph/schema.json",
    query_path = "graphql/amm-subgraph/pool-non-zero-liquidity-positions-at-block.gql"
)]
pub struct PoolNonZeroLiquidityPositionsAtBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/amm-subgraph/schema.json",
    query_path = "graphql/amm-subgraph/pool-updates-in-range.gql",
    response_derives = "Debug"
)]
pub struct PoolUpdatesInRange;

// Blocks subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/blocks-subgraph/schema.json",
    query_path = "graphql/blocks-subgraph/latest-block-with-offset.gql"
)]
pub struct LatestBlockWithOffset;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/blocks-subgraph/schema.json",
    query_path = "graphql/blocks-subgraph/block-at-timestamp.gql",
    response_derives = "Debug"
)]
pub struct BlockAtTimestamp;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/blocks-subgraph/schema.json",
    query_path = "graphql/blocks-subgraph/block-timestamp.gql"
)]
#[cfg(feature = "cli")]
pub struct BlockTimestamp;

// Metrom subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/metrom-subgraph/schema.json",
    query_path = "graphql/metrom-subgraph/metrom-deployment-block.gql"
)]
pub struct MetromDeploymentBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/metrom-subgraph/schema.json",
    query_path = "graphql/metrom-subgraph/new-campaigns-in-blocks-range.gql"
)]
pub struct NewCampaignsInBlocksRange;
