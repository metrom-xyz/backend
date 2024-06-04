use graphql_client::GraphQLQuery;

type BigInt = metrom_commons::types::BigInt;
type Bytes = metrom_commons::types::Bytes;

// AMM subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/amm-subgraph/schema.json",
    query_path = "graphql/amm-subgraph/pool-info.gql"
)]
pub struct PoolInfo;

// Metrom subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/metrom-subgraph/schema.json",
    query_path = "graphql/metrom-subgraph/sorted-paginated-campaigns.gql"
)]
pub struct SortedPaginatedCampaigns;

// Metrom subgraph queries

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql/metrom-subgraph/schema.json",
    query_path = "graphql/metrom-subgraph/whitelisted-reward-tokens.gql"
)]
pub struct WhitelistedRewardTokens;
