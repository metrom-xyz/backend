use crate::types;
use graphql_client::GraphQLQuery;

type BigInt = types::BigInt;
type Bytes = String;

// AMM subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/amm-subgraph/schema.json",
    query_path = "graphql-schemas/amm-subgraph/pool-id.gql"
)]
pub struct PoolId;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/amm-subgraph/schema.json",
    query_path = "graphql-schemas/amm-subgraph/pool-tick-at-block.gql"
)]
pub struct PoolTickAtBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/amm-subgraph/schema.json",
    query_path = "graphql-schemas/amm-subgraph/pool-non-zero-liquidity-positions-at-block.gql"
)]
pub struct PoolNonZeroLiquidityPositionsAtBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/amm-subgraph/schema.json",
    query_path = "graphql-schemas/amm-subgraph/pool-updates-in-blocks-range.gql",
    response_derives = "Debug"
)]
pub struct PoolUpdatesInBlocksRange;

// Blocks subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/blocks-subgraph/schema.json",
    query_path = "graphql-schemas/blocks-subgraph/latest-block-with-offset.gql"
)]
pub struct LatestBlockWithOffset;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/blocks-subgraph/schema.json",
    query_path = "graphql-schemas/blocks-subgraph/block-at-timestamp.gql"
)]
pub struct BlockAtTimestamp;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/blocks-subgraph/schema.json",
    query_path = "graphql-schemas/blocks-subgraph/block-timestamp.gql"
)]
#[cfg(feature = "cli")]
pub struct BlockTimestamp;

// Metrom subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/metrom-subgraph/schema.json",
    query_path = "graphql-schemas/metrom-subgraph/factory-deployment-block.gql"
)]
pub struct FactoryDeploymentBlock;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/metrom-subgraph/schema.json",
    query_path = "graphql-schemas/metrom-subgraph/new-campaigns-in-blocks-range.gql"
)]
pub struct NewCampaignsInBlocksRange;
