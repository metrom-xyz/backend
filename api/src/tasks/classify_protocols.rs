use std::{collections::HashSet, sync::Arc};

use anyhow::Context;
use metrom_commons::{
    get_nested, nested_entry_or_default,
    types::{ByChainTypeAndId, address::Address},
};
use metrom_resolver_client::{ResolverClient, TokenDetails};

use crate::db::Db;

pub struct ClassifyProtocolsParams {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn classify_protocols(params: Arc<ClassifyProtocolsParams>) -> anyhow::Result<()> {
    let intrinsic = params
        .db
        .resolve_intrinsic_protocols()
        .await
        .context("Could not resolve intrinsic protocols")?;
    if intrinsic > 0 {
        tracing::info!("Classified {intrinsic} campaigns by intrinsic protocol");
    }

    let unresolved = params
        .db
        .get_unresolved_fungible_asset_targets()
        .await
        .context("Could not fetch unresolved fungible asset targets")?;
    if unresolved.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashSet<Address>> = Default::default();
    for target in &unresolved {
        nested_entry_or_default!(selector, target.chain_type, target.chain_id).insert(target.asset);
    }

    let details = params
        .resolver
        .resolve_token_details(selector)
        .await
        .context("Could not resolve token details for fungible asset classification")?;

    let mut classified = 0;
    let mut resolved = Vec::with_capacity(unresolved.len());
    for target in unresolved {
        let slug =
            get_nested!(details, target.chain_type, target.chain_id, target.asset).map(|details| {
                match details {
                    TokenDetails::Lp(lp) => lp.dex.clone(),
                    TokenDetails::Protocol(protocol) => protocol.slug.clone(),
                }
            });

        if slug.is_some() {
            classified += 1;
        }
        resolved.push((target, slug));
    }

    params
        .db
        .set_fungible_target_protocols(resolved)
        .await
        .context("Could not persist fungible asset campaign protocols")?;

    tracing::info!("Classified {classified} fungible asset campaigns by protocol");

    Ok(())
}
