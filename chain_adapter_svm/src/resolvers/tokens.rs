use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};

use anchor_lang::prelude::{Pubkey, program_pack::Pack};
use anyhow::Context;
use borsh::BorshDeserialize;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_chain_adapter_commons::Token;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_program::pubkey;
use spl_token_interface::{native_mint, state::Mint};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

const MPL_TOKEN_METADATA_ID: Pubkey = pubkey!("metaqbxxUerdq28cj1RbAWkYQm3ybzjb6a8bt518x1s");

#[derive(BorshDeserialize, Debug)]
#[allow(dead_code)]
struct Metadata {
    key: u8,
    update_authority: Pubkey,
    mint: Pubkey,
    name: String,
    symbol: String,
}

struct ResolvedMetadata {
    name: String,
    symbol: String,
}

pub struct TokensResolver {
    chain_id: i32,
    db: Arc<Db>,
    rpc_client: Arc<RpcClient>,
    rate_limiter: DefaultDirectRateLimiter,
}

impl TokensResolver {
    pub fn new(chain_id: i32, db: Arc<Db>, rpc_client: Arc<RpcClient>, max_rps: u32) -> Self {
        Self {
            chain_id,
            db,
            rpc_client,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
        }
    }

    pub async fn resolve(
        &self,
        pubkeys: HashSet<Pubkey>,
    ) -> anyhow::Result<HashMap<Pubkey, Token>> {
        if pubkeys.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved = self
            .db
            .read_tokens(self.chain_id, &pubkeys)
            .await
            .context("Could not read tokens from the database")?;

        let unresolved_pubkeys = pubkeys
            .into_iter()
            .filter(|pubkey| !resolved.contains_key(pubkey))
            .collect::<Vec<Pubkey>>();

        if unresolved_pubkeys.is_empty() {
            return Ok(resolved);
        }

        let (decimals, metadatas) = futures::try_join!(
            self.fetch_decimals(&unresolved_pubkeys),
            self.fetch_metadata(&unresolved_pubkeys)
        )
        .context("Cannot resolve both decimals and metadatas")?;

        let mut decimals = decimals.into_iter();
        let mut metadatas = metadatas.into_iter();
        let mut to_cache = HashMap::new();
        for pubkey in unresolved_pubkeys {
            let decimals = decimals.next().unwrap();
            let decimals = if let Some(decimals) = decimals {
                decimals
            } else {
                tracing::warn!("No decimals resolved for pubkey {pubkey}");
                continue;
            };

            let metadata = metadatas.next().unwrap();
            let (name, symbol) = match metadata {
                Some(metadata) => (metadata.name, metadata.symbol),
                None => {
                    tracing::warn!(
                        "No Metaplex metadata for pubkey {pubkey}, falling back to empty name/symbol"
                    );
                    (String::new(), String::new())
                }
            };

            let resolved_token = Token {
                decimals: decimals as i32,
                name,
                symbol,
            };

            resolved.insert(pubkey, resolved_token.clone());
            to_cache.insert(pubkey, resolved_token);
        }

        self.db
            .write_tokens(self.chain_id, to_cache)
            .await
            .context("Could not store resolved tokens to the database")?;

        Ok(resolved)
    }

    async fn fetch_decimals(&self, pubkeys: &[Pubkey]) -> anyhow::Result<Vec<Option<u8>>> {
        let mut out = Vec::with_capacity(pubkeys.len());

        self.rate_limiter.until_ready().await;
        let accounts = self
            .rpc_client
            .get_multiple_accounts(pubkeys)
            .await
            .context("Could not get token decimals")?;

        for (account, pubkey) in accounts.into_iter().zip(pubkeys.iter()) {
            let decimals = if *pubkey == native_mint::ID {
                Some(9)
            } else if let Some(account) = account {
                let mint = Mint::unpack(&account.data)?;
                Some(mint.decimals)
            } else {
                None
            };

            out.push(decimals);
        }

        Ok(out)
    }

    async fn fetch_metadata(
        &self,
        pubkeys: &[Pubkey],
    ) -> anyhow::Result<Vec<Option<ResolvedMetadata>>> {
        let mut metadata_pdas = Vec::with_capacity(pubkeys.len());
        for pubkey in pubkeys {
            let program_id: Pubkey = MPL_TOKEN_METADATA_ID.to_bytes().into();
            let (metadata_pda, _) = Pubkey::find_program_address(
                &[b"metadata", MPL_TOKEN_METADATA_ID.as_ref(), pubkey.as_ref()],
                &program_id,
            );
            metadata_pdas.push(metadata_pda);
        }

        self.rate_limiter.until_ready().await;
        let accounts = self
            .rpc_client
            .get_multiple_accounts(&metadata_pdas)
            .await
            .context("Could not get token metadatas")?;

        let mut out = Vec::with_capacity(metadata_pdas.len());
        for account in accounts {
            let metadata = if let Some(account) = account {
                let mut data: &[u8] = &account.data;
                let metadata = Metadata::deserialize(&mut data)?;

                Some(ResolvedMetadata {
                    name: metadata.name.trim_matches('\0').to_string(),
                    symbol: metadata.symbol.trim_matches('\0').to_string(),
                })
            } else {
                None
            };

            out.push(metadata);
        }

        Ok(out)
    }
}

#[cfg(test)]
mod test {
    use anchor_lang::pubkey;

    use super::*;

    #[tokio::test]
    async fn test_resolve_wsol() {
        let mut db = Db::new();
        db.expect_read_tokens()
            .return_once(|_, _| Ok(HashMap::new()));
        db.expect_write_tokens().return_once(|_, _| Ok(1u64));

        let resolver = TokensResolver::new(
            101,
            Arc::new(db),
            Arc::new(RpcClient::new("https://api.mainnet.solana.com".to_string())),
            2,
        );

        let wsol = pubkey!("So11111111111111111111111111111111111111112");
        let jup = pubkey!("JUPyiwrYJFskUPiHa7hkeR8VUtAeFoSYbKedZNsDvCN");

        let mut pubkeys = HashSet::new();
        pubkeys.insert(wsol);
        pubkeys.insert(jup);

        let mut resolved = resolver.resolve(pubkeys).await.unwrap();

        let wsol = resolved.remove(&wsol).unwrap();
        let jup = resolved.remove(&jup).unwrap();

        assert_eq!(wsol.name, "Wrapped SOL");
        assert_eq!(wsol.symbol, "SOL");
        assert_eq!(wsol.decimals, 9);

        assert_eq!(jup.name, "Jupiter");
        assert_eq!(jup.symbol, "JUP");
        assert_eq!(jup.decimals, 6);
    }
}
