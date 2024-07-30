use std::collections::HashMap;

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::clients::subgraph::SubgraphQueryError;

use crate::subgraph::{AmmSubgraphClient, Pool};

pub async fn fetch_pools_across_amms(
    amm_subgraph_clients: &[AmmSubgraphClient],
) -> Result<(usize, HashMap<String, Vec<Pool>>), SubgraphQueryError> {
    let mut futures = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_pools())
        .collect::<FuturesUnordered<_>>();

    let mut pools_fetched = 0;
    let mut pools_by_chain = HashMap::new();
    while let Some(res) = futures.next().await {
        let (amm, pools) = res?;
        pools_fetched += pools.len();
        pools_by_chain.insert(amm, pools);
    }

    Ok((pools_fetched, pools_by_chain))
}
