use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{clients::gql::GqlClient, gql::aptos_indexer_api_schema as schema};

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aptos-indexer-api", graphql_type = "processor_status")]
struct ProcessorStatus {
    #[cynic(rename = "last_transaction_timestamp")]
    last_transaction_timestamp: Option<NaiveDateTime>,
}

#[derive(QueryVariables, Debug)]
struct ProcessorStatusVariables {
    processors: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "ProcessorStatusVariables"
)]
struct ProcessorStatusQuery {
    #[arguments(where: { processor: { _in: $processors } })]
    #[cynic(rename = "processor_status")]
    processor_status: Vec<ProcessorStatus>,
}

pub async fn check_processor_ready(
    client: &GqlClient,
    timestamp: NaiveDateTime,
    processors: Vec<&str>,
) -> anyhow::Result<bool> {
    let statuses = client
        .query(ProcessorStatusQuery::build(ProcessorStatusVariables {
            processors: Some(
                processors
                    .clone()
                    .into_iter()
                    .map(|processor| processor.into())
                    .collect(),
            ),
        }))
        .in_current_span()
        .await?
        .processor_status;

    for status in statuses {
        let processor_timestamp = status.last_transaction_timestamp.context(
            "No last transaction timestamp attribute on processor status entity for processor",
        )?;
        if processor_timestamp < timestamp {
            return Ok(false);
        }
    }

    Ok(true)
}
