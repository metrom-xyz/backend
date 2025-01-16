use std::collections::HashMap;

use alloy::primitives::{Address, B256, U256};
use metrom_commons::types::merkle_tree::{GetMerkleProofError, MerkleTree, RewardAssignment};
use thiserror::Error;
use tokio_postgres::{
    types::{ToSql, Type},
    Row,
};

use super::Db;

pub struct PartialClaim {
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token_address: Address,
    pub amount: U256,
}

pub struct Claim {
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token_address: Address,
    pub amount: U256,
    pub proof: Vec<B256>,
}

#[derive(Error, Debug)]
pub enum GetClaimsError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch claims from the database")]
    FetchClaims(#[source] tokio_postgres::Error),
    #[error("Could not build full claims from partial ones")]
    BuildFullClaims(#[source] BuildFullClaimsError),
}

#[derive(Error, Debug)]
pub enum BuildFullClaimsError {
    #[error("Could not deserialize claims from the database")]
    DeserializeClaims(#[source] tokio_postgres::Error),
    #[error("Could not fetch Merkle trees from the database")]
    FetchMerkleTree(#[source] tokio_postgres::Error),
    #[error("Could not deserialize Merkle trees from the database")]
    DeserializeMerkleTree(#[source] tokio_postgres::Error),
    #[error("Could not find Merkle tree for campaign with id {1} in chain with id {0}")]
    NoMerkleTree(i32, B256),
    #[error("Could not get Merkle tree inclusion proof for claim on campaign with id {1} in chain with id {0}")]
    Proof(i32, B256, #[source] GetMerkleProofError),
}

impl Db {
    pub async fn get_claims(
        &self,
        user: Address,
        chain_id: Option<i32>,
        dex: Option<&String>,
        pool: Option<Address>,
    ) -> Result<Vec<Claim>, GetClaimsError> {
        let mut query = "
            SELECT
                cl.chain_id,
                cl.campaign_id,
                cl.token_address,
                cl.amount
            FROM claims cl
                JOIN campaigns ca
                    ON cl.chain_id = ca.chain_id
                    AND cl.campaign_id = ca.id
                LEFT JOIN amm_pools p ON p.chain_id = ca.chain_id
                    AND p.campaign_id = ca.id
            WHERE cl.account = $1"
            .to_string();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![(&user.0, Type::BYTEA)];

        if let Some(chain_id) = chain_id.as_ref() {
            params.push((chain_id, Type::INT4));
            query.push_str(&format!(" AND cl.chain_id = ${}", params.len()));
        }

        if let Some(dex) = dex {
            params.push((dex, Type::VARCHAR));
            query.push_str(&format!(" AND p.dex = ${}", params.len()));
        }

        if let Some(pool) = pool.as_ref() {
            params.push((&pool.0, Type::BYTEA));
            query.push_str(&format!(" AND p.address = ${}", params.len()));
        }

        let connection = self.0.get().await.map_err(GetClaimsError::Connect)?;
        let rows = connection
            .query_typed(&query, &params)
            .await
            .map_err(GetClaimsError::FetchClaims)?;

        self.build_full_claims(user, connection, rows)
            .await
            .map_err(GetClaimsError::BuildFullClaims)
    }

    pub async fn get_reimbursements(
        &self,
        chain_id_campaign_id_tuples: Vec<(i32, B256)>,
    ) -> Result<Vec<Claim>, GetClaimsError> {
        if chain_id_campaign_id_tuples.is_empty() {
            return Ok(vec![]);
        }

        let (chain_ids, campaign_ids) = chain_id_campaign_id_tuples.into_iter().fold(
            (vec![], vec![]),
            |mut acc, (chain_id, campaign_id)| {
                acc.0.push(chain_id);
                acc.1.push(campaign_id);
                acc
            },
        );

        let connection = self.0.get().await.map_err(GetClaimsError::Connect)?;
        let rows = connection
            .query_typed(
                "SELECT
                    chain_id,
                    campaign_id,
                    token_address,
                    amount
                FROM claims
                WHERE
                    account = '\\x0000000000000000000000000000000000000000'::BYTEA
                    AND (chain_id, campaign_id) IN (SELECT UNNEST($1::INTEGER[]), UNNEST($2::BYTEA[]))",
                &[
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .map_err(GetClaimsError::FetchClaims)?;

        self.build_full_claims(Address::ZERO, connection, rows)
            .await
            .map_err(GetClaimsError::BuildFullClaims)
    }

    async fn build_full_claims(
        &self,
        account: Address,
        connection: deadpool_postgres::Client,
        rows: Vec<Row>,
    ) -> Result<Vec<Claim>, BuildFullClaimsError> {
        let PartialClaimsBundle {
            chain_ids,
            campaign_ids,
            claims,
        } = partial_claims_bundle_from_rows(rows)
            .map_err(BuildFullClaimsError::DeserializeClaims)?;

        let rows = connection
            .query_typed(
                "SELECT chain_id, campaign_id, leaves FROM merkle_trees WHERE (chain_id, campaign_id) IN (SELECT UNNEST($1::INTEGER[]), UNNEST($2::BYTEA[]))",
                &[(&chain_ids, Type::INT4_ARRAY), (&campaign_ids, Type::BYTEA_ARRAY)],
            )
            .await
            .map_err(BuildFullClaimsError::FetchMerkleTree)?;

        let merkle_trees_by_chain_id_and_campaign_id =
            merkle_trees_from_rows(rows).map_err(BuildFullClaimsError::DeserializeMerkleTree)?;

        let mut full_claims = vec![];
        for claim in claims.into_iter() {
            let merkle_tree = merkle_trees_by_chain_id_and_campaign_id
                .get(&claim.chain_id)
                .ok_or(BuildFullClaimsError::NoMerkleTree(
                    claim.chain_id,
                    claim.campaign_id,
                ))?
                .get(&claim.campaign_id)
                .ok_or(BuildFullClaimsError::NoMerkleTree(
                    claim.chain_id,
                    claim.campaign_id,
                ))?;

            let proof = merkle_tree
                .proof(&RewardAssignment {
                    account,
                    token_address: claim.token_address,
                    amount: claim.amount,
                })
                .map_err(|err| {
                    BuildFullClaimsError::Proof(claim.chain_id, claim.campaign_id, err)
                })?;

            full_claims.push(Claim {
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
    pub chain_ids: Vec<i32>,
    pub campaign_ids: Vec<B256>,
    pub claims: Vec<PartialClaim>,
}

fn partial_claims_bundle_from_rows(
    rows: Vec<Row>,
) -> Result<PartialClaimsBundle, tokio_postgres::Error> {
    let mut bundle = PartialClaimsBundle {
        chain_ids: vec![],
        campaign_ids: vec![],
        claims: vec![],
    };

    for row in rows.into_iter() {
        let chain_id = row.try_get("chain_id")?;
        let campaign_id = row.try_get("campaign_id")?;

        bundle.chain_ids.push(chain_id);
        bundle.campaign_ids.push(campaign_id);
        bundle.claims.push(PartialClaim {
            chain_id,
            campaign_id,
            token_address: Address(row.try_get("token_address")?),
            amount: row.try_get("amount")?,
        });
    }

    Ok(bundle)
}

fn merkle_trees_from_rows(
    rows: Vec<Row>,
) -> Result<HashMap<i32, HashMap<B256, MerkleTree>>, tokio_postgres::Error> {
    let mut merkle_trees: HashMap<i32, HashMap<B256, MerkleTree>> = HashMap::new();
    for row in rows.into_iter() {
        let chain_id = row.try_get("chain_id")?;
        let campaign_id = row.try_get("campaign_id")?;

        merkle_trees
            .entry(chain_id)
            .or_default()
            .insert(campaign_id, row.try_get("leaves")?);
    }

    Ok(merkle_trees)
}
