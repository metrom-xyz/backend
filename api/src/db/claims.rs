use std::collections::HashMap;

use alloy::primitives::{B256, U256};
use anyhow::Context;
use metrom_commons::types::{
    ByChainTypeAndId,
    address::Address,
    amm_pool_id::AmmPoolId,
    chain_type::ChainType,
    merkle_tree::{MerkleTree, RewardAssignment},
};
use tokio_postgres::{
    Row,
    types::{ToSql, Type},
};

use super::Db;

pub struct PartialClaim {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token_address: Address,
    pub amount: U256,
}

pub struct Claim {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token_address: Address,
    pub amount: U256,
    pub proof: Vec<B256>,
}

impl Db {
    pub async fn get_claims(
        &self,
        user: Address,
        chain_type: Option<ChainType>,
        chain_id: Option<i32>,
        dex: Option<&String>,
        pool: Option<AmmPoolId>,
    ) -> anyhow::Result<Vec<Claim>> {
        let mut query = "
            SELECT
                cl.chain_type,
                cl.chain_id,
                cl.campaign_id,
                cl.token_address,
                cl.amount
            FROM claims cl
                JOIN campaigns ca ON cl.chain_type = ca.chain_type
                    AND cl.chain_id = ca.chain_id
                    AND cl.campaign_id = ca.id
                LEFT JOIN amm_pools p ON p.chain_type = ca.chain_type
                    AND p.chain_id = ca.chain_id
                    AND p.campaign_id = ca.id
            WHERE cl.account = $1"
            .to_string();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![(&user, Type::BYTEA)];

        if let Some(ref chain_type) = chain_type {
            params.push((chain_type, Type::VARCHAR));
            query.push_str(&format!(" AND cl.chain_type = ${}", params.len()));
        }

        if let Some(ref chain_id) = chain_id {
            params.push((chain_id, Type::INT4));
            query.push_str(&format!(" AND cl.chain_id = ${}", params.len()));
        }

        if let Some(dex) = dex {
            params.push((dex, Type::VARCHAR));
            query.push_str(&format!(" AND p.dex = ${}", params.len()));
        }

        if let Some(ref pool) = pool {
            params.push((pool, Type::BYTEA));
            query.push_str(&format!(" AND p.id = ${}", params.len()));
        }

        let connection = self.0.get().await?;
        let rows = connection.query_typed(&query, &params).await?;

        self.build_full_claims(Some(user), connection, rows).await
    }

    pub async fn get_reimbursements(
        &self,
        chain_type_chain_id_campaign_id_tuples: Vec<(ChainType, i32, B256)>,
    ) -> anyhow::Result<Vec<Claim>> {
        if chain_type_chain_id_campaign_id_tuples.is_empty() {
            return Ok(vec![]);
        }

        let (chain_types, chain_ids, campaign_ids) =
            chain_type_chain_id_campaign_id_tuples.into_iter().fold(
                (vec![], vec![], vec![]),
                |mut acc, (chain_type, chain_id, campaign_id)| {
                    acc.0.push(chain_type);
                    acc.1.push(chain_id);
                    acc.2.push(campaign_id);
                    acc
                },
            );

        let connection = self.0.get().await?;
        let rows = connection
            .query_typed(
                "SELECT
                    chain_type,
                    chain_id,
                    campaign_id,
                    token_address,
                    amount
                FROM claims
                WHERE
                    account IN (
                        '\\x0000000000000000000000000000000000000000',
                        '\\x0000000000000000000000000000000000000000000000000000000000000000'
                    )
                    AND (chain_type, chain_id, campaign_id) IN (
                        SELECT UNNEST($1::VARCHAR[]), UNNEST($2::INTEGER[]), UNNEST($3::BYTEA[])
                    )",
                &[
                    (&chain_types, Type::VARCHAR_ARRAY),
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        self.build_full_claims(None, connection, rows).await
    }

    async fn build_full_claims(
        &self,
        account: Option<Address>,
        connection: deadpool_postgres::Client,
        rows: Vec<Row>,
    ) -> anyhow::Result<Vec<Claim>> {
        let PartialClaimsBundle {
            chain_types,
            chain_ids,
            campaign_ids,
            claims,
        } = partial_claims_bundle_from_rows(rows)?;

        let rows = connection
            .query_typed(
                "SELECT chain_type, chain_id, campaign_id, leaves
                FROM merkle_trees WHERE (chain_type, chain_id, campaign_id) IN (
                    SELECT UNNEST($1::VARCHAR[]), UNNEST($2::INTEGER[]), UNNEST($3::BYTEA[])
                )",
                &[
                    (&chain_types, Type::VARCHAR_ARRAY),
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let merkle_trees_by_chain_type_chain_id_and_campaign_id = merkle_trees_from_rows(rows)?;

        let mut full_claims = vec![];
        for claim in claims.into_iter() {
            let merkle_tree = merkle_trees_by_chain_type_chain_id_and_campaign_id
                .get(&claim.chain_type)
                .with_context(|| {
                    format!("No Merkle trees found for chain type {}", claim.chain_type)
                })?
                .get(&claim.chain_id)
                .with_context(|| {
                    format!(
                        "No Merkle trees found for chain type {} and chain id {}",
                        claim.chain_type, claim.chain_id
                    )
                })?
                .get(&claim.campaign_id)
                .with_context(|| {
                    format!(
                        "No Merkle tree found for campaign with id {} in chain with type {} and id {}",
                        claim.campaign_id, claim.chain_type, claim.chain_id
                    )
                })?;

            let proof = merkle_tree.proof(&RewardAssignment {
                account: account.unwrap_or_else(|| claim.chain_type.zero_address()),
                token_address: claim.token_address,
                amount: claim.amount,
            })?;

            full_claims.push(Claim {
                chain_type: claim.chain_type,
                chain_id: claim.chain_id,
                campaign_id: claim.campaign_id,
                token_address: claim.token_address,
                amount: claim.amount,
                proof,
            });
        }

        Ok(full_claims)
    }
}

struct PartialClaimsBundle {
    pub chain_types: Vec<ChainType>,
    pub chain_ids: Vec<i32>,
    pub campaign_ids: Vec<B256>,
    pub claims: Vec<PartialClaim>,
}

fn partial_claims_bundle_from_rows(rows: Vec<Row>) -> anyhow::Result<PartialClaimsBundle> {
    let mut bundle = PartialClaimsBundle {
        chain_types: vec![],
        chain_ids: vec![],
        campaign_ids: vec![],
        claims: vec![],
    };

    for row in rows.into_iter() {
        let chain_type = row.try_get("chain_type")?;
        let chain_id = row.try_get("chain_id")?;
        let campaign_id = row.try_get("campaign_id")?;

        bundle.chain_types.push(chain_type);
        bundle.chain_ids.push(chain_id);
        bundle.campaign_ids.push(campaign_id);
        bundle.claims.push(PartialClaim {
            chain_type,
            chain_id,
            campaign_id,
            token_address: row.try_get("token_address")?,
            amount: row.try_get("amount")?,
        });
    }

    Ok(bundle)
}

fn merkle_trees_from_rows(
    rows: Vec<Row>,
) -> anyhow::Result<ByChainTypeAndId<HashMap<B256, MerkleTree>>> {
    let mut merkle_trees: HashMap<ChainType, HashMap<i32, HashMap<B256, MerkleTree>>> =
        HashMap::new();
    for row in rows.into_iter() {
        let chain_type = row.try_get("chain_type")?;
        let chain_id = row.try_get("chain_id")?;
        let campaign_id = row.try_get("campaign_id")?;

        merkle_trees
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(
                campaign_id,
                MerkleTree {
                    chain_type,
                    nodes: row.try_get("leaves")?,
                },
            );
    }

    Ok(merkle_trees)
}
