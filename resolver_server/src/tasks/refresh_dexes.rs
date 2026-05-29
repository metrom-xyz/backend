use std::sync::Arc;

use metrom_commons::types::ByChainTypeAndId;

use crate::{db::Db, resolvers::coingecko::CoingeckoResolver};

pub struct RefreshDexesParams {
    pub db: Arc<Db>,
    pub coingecko_resolver: Arc<CoingeckoResolver>,
    pub geckoterminal_network_ids: ByChainTypeAndId<String>,
}

pub async fn refresh_dexes(params: Arc<RefreshDexesParams>) {
    for (chain_type, by_id) in &params.geckoterminal_network_ids {
        for chain_id in by_id.keys() {
            let chain_type = *chain_type;
            let chain_id = *chain_id;

            let dexes = match params
                .coingecko_resolver
                .fetch_dexes_onchain(chain_type, chain_id)
                .await
            {
                Ok(dexes) => dexes,
                Err(err) => {
                    tracing::warn!(
                        %chain_type,
                        chain_id,
                        "Could not fetch dexes from Coingecko for periodic refresh: {err:?}",
                    );
                    continue;
                }
            };

            if dexes.is_empty() {
                continue;
            }

            if let Err(err) = params.db.write_dexes(chain_type, chain_id, dexes).await {
                tracing::warn!(
                    %chain_type,
                    chain_id,
                    "Could not persist refreshed dexes during periodic refresh: {err:?}",
                );
            }
        }
    }
}
