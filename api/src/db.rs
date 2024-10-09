use std::{
    collections::{HashMap, HashSet},
    fs, io,
    time::Duration,
};

use chrono::{NaiveDateTime, Utc};
use diesel::{
    pg::Pg,
    prelude::*,
    sql_query,
    sql_types::{Array, Bytea, Jsonb, Nullable, Numeric, Text, Timestamp},
    SelectableHelper,
};
use diesel_async::{
    pooled_connection::{
        deadpool::{BuildError, Pool as DeadpoolPool, PoolError},
        AsyncDieselConnectionManager, ManagerConfig,
    },
    AsyncPgConnection, RunQueryDsl,
};
use futures::FutureExt;
use metrom_commons::types::{
    db_schema::{campaigns, claims, merkle_trees, pools, tokens},
    raw_specification::RawSpecification,
    Address, BigDecimal, BigUint, Bytes32, Claim, GetMerkleProofError, MerkleTree,
    Token as DbToken,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::{
    commons::{SCALE_2, SCALE_4},
    types::{
        CampaignInfo, CampaignStatus, ClaimInfo, DbConfig, PoolInfo, PoolInfoWithAmm,
        PricedTokenInfo, RewardWithUsdPrice, Token,
    },
};

#[derive(Error, Debug)]
pub enum GetPoolInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum GetCampaignInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum GetCampaignInfoError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
    #[error("Could not find campaign with id {0} in chain with id {1}")]
    NotFound(Bytes32, BigUint),
}

#[derive(Error, Debug)]
pub enum GetClaimInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
    #[error("Could not find Merkle tree for campaign with id {0}")]
    NoMerkleTree(Bytes32),
    #[error("Could not get Merkle tree inclusion proof for claim on campaign with id {0}")]
    Proof(Bytes32, #[source] GetMerkleProofError),
}

#[derive(Error, Debug)]
pub enum GetPricedTokenInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum GetUnpricedTokenInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum GetReimboursementInfosError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
    #[error("Could not find Merkle tree for campaign with id {0}")]
    NoMerkleTree(Bytes32),
    #[error(
        "Could not get Merkle tree inclusion proof for reimboursement on campaign with id {0}"
    )]
    Proof(Bytes32, #[source] GetMerkleProofError),
}

#[derive(Error, Debug)]
pub enum ConnectError {
    #[error("Could not read certificate file at the provided path")]
    ReadCertificateFile(#[source] io::Error),
    #[error("Could not load certificate")]
    LoadCertificate(#[source] native_tls::Error),
    #[error("Could not build TLS connector")]
    BuildTlsConnector(#[source] native_tls::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[source] BuildError),
    #[error("Could not get connection from pool")]
    GetConnection(#[source] PoolError),
}

#[derive(Debug, QueryableByName)]
#[diesel(check_for_backend(Pg))]
pub struct RawCampaignInfo {
    #[diesel(sql_type = Numeric)]
    pub chain_id: BigUint,
    #[diesel(sql_type = Bytea)]
    pub id: Bytes32,
    #[diesel(sql_type = Timestamp)]
    pub from: NaiveDateTime,
    #[diesel(sql_type = Timestamp)]
    pub to: NaiveDateTime,
    #[diesel(sql_type = Timestamp)]
    pub created_at: NaiveDateTime,
    #[diesel(sql_type = Nullable<Timestamp>)]
    pub snapshotted_at: Option<NaiveDateTime>,

    #[diesel(sql_type = Bytea)]
    pub pool_address: Address,
    #[diesel(sql_type = Numeric)]
    pub pool_fee: BigDecimal,
    #[diesel(sql_type = Text)]
    pub amm: String,

    #[diesel(sql_type = Bytea)]
    pub token0_address: Address,
    #[diesel(sql_type = Text)]
    pub token0_symbol: String,
    #[diesel(sql_type = Text)]
    pub token0_name: String,
    #[diesel(sql_type = Numeric)]
    pub token0_decimals: BigUint,

    #[diesel(sql_type = Bytea)]
    pub token1_address: Address,
    #[diesel(sql_type = Text)]
    pub token1_symbol: String,
    #[diesel(sql_type = Text)]
    pub token1_name: String,
    #[diesel(sql_type = Numeric)]
    pub token1_decimals: BigUint,

    #[diesel(sql_type = Numeric)]
    pub reward_amount: BigUint,
    #[diesel(sql_type = Bytea)]
    pub reward_address: Address,
    #[diesel(sql_type = Text)]
    pub reward_symbol: String,
    #[diesel(sql_type = Text)]
    pub reward_name: String,
    #[diesel(sql_type = Numeric)]
    pub reward_decimals: BigUint,
    #[diesel(sql_type = Nullable<Numeric>)]
    pub reward_usd_price: Option<BigDecimal>,
    #[diesel(sql_type = Nullable<Numeric>)]
    pub pool_usd_tvl: Option<BigDecimal>,

    #[diesel(sql_type = Nullable<Jsonb>)]
    pub specification: Option<RawSpecification>,
}

#[derive(Debug, QueryableByName)]
#[diesel(check_for_backend(Pg))]
pub struct RawPoolInfo {
    #[diesel(sql_type = Bytea)]
    pub address: Address,
    #[diesel(sql_type = Numeric)]
    pub fee: BigDecimal,
    #[diesel(sql_type = Numeric)]
    pub tvl: BigDecimal,

    #[diesel(sql_type = Bytea)]
    pub token0_address: Address,
    #[diesel(sql_type = Text)]
    pub token0_symbol: String,
    #[diesel(sql_type = Text)]
    pub token0_name: String,
    #[diesel(sql_type = Numeric)]
    pub token0_decimals: BigUint,

    #[diesel(sql_type = Bytea)]
    pub token1_address: Address,
    #[diesel(sql_type = Text)]
    pub token1_symbol: String,
    #[diesel(sql_type = Text)]
    pub token1_name: String,
    #[diesel(sql_type = Numeric)]
    pub token1_decimals: BigUint,
}

#[derive(Debug, QueryableByName)]
#[diesel(check_for_backend(Pg))]
pub struct RawPricedTokenInfo {
    #[diesel(sql_type = Bytea)]
    pub address: Address,
    #[diesel(sql_type = Text)]
    pub symbol: String,
    #[diesel(sql_type = Text)]
    pub name: String,
    #[diesel(sql_type = Numeric)]
    pub decimals: BigUint,
    #[diesel(sql_type = Numeric)]
    pub price: BigDecimal,
}

#[derive(Clone)]
pub struct Db {
    connection_pool: DeadpoolPool<AsyncPgConnection>,
}

impl Db {
    pub async fn connect(db_config: &DbConfig) -> Result<Self, ConnectError> {
        let mut config = ManagerConfig::default();
        if let Some(ca_certificate_path) = &db_config.ca_certificate_path {
            let cert = fs::read(ca_certificate_path).map_err(ConnectError::ReadCertificateFile)?;
            let cert = Certificate::from_pem(&cert).map_err(ConnectError::LoadCertificate)?;
            let connector = TlsConnector::builder()
                .add_root_certificate(cert)
                .build()
                .map_err(ConnectError::BuildTlsConnector)?;
            let connector = MakeTlsConnector::new(connector);

            config.custom_setup = Box::new(move |url| {
                let connector = connector.clone();

                async {
                    let (client, connection) = tokio_postgres::connect(url, connector)
                        .await
                        .map_err(|e| ConnectionError::BadConnection(e.to_string()))?;
                    tokio::spawn(async move {
                        if let Err(e) = connection.await {
                            tracing::error!("Database connection: {e:?}");
                        }
                    });
                    AsyncPgConnection::try_from(client).await
                }
                .boxed()
            });
        }

        let pool = DeadpoolPool::builder(
            AsyncDieselConnectionManager::<AsyncPgConnection>::new_with_config(
                &db_config.connection_string,
                config,
            ),
        )
        .max_size(5)
        .build()
        .map_err(ConnectError::BuildConnectionPool)?;
        let _ = pool.get().await.map_err(ConnectError::GetConnection)?;
        Ok(Self {
            connection_pool: pool,
        })
    }

    pub async fn get_pool_infos(
        &self,
        chain_id: BigUint,
        amm: String,
        stale_measurements_limit: Duration,
        min_tvl_usd: BigDecimal,
    ) -> Result<Vec<PoolInfo>, GetPoolInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetPoolInfosError::Connect)?;

        let upper_timestamp_limit = Utc::now();
        let lower_timestamp_limit = upper_timestamp_limit - stale_measurements_limit;

        let raw_pool_infos = sql_query(
            "SELECT p.address AS address,
                p.fee AS fee,
                ltvl.tvl AS tvl,
                t0.address AS token0_address,
                t0.symbol AS token0_symbol,
                t0.name AS token0_name,
                t0.decimals AS token0_decimals,
                t1.address AS token1_address,
                t1.symbol AS token1_symbol,
                t1.name AS token1_name,
                t1.decimals AS token1_decimals
            FROM pools p
                JOIN tokens t0 ON p.chain_id = t0.chain_id
                AND p.token0_address = t0.address
                JOIN tokens t1 ON p.chain_id = t1.chain_id
                AND p.token1_address = t1.address
                JOIN (
                    SELECT DISTINCT ON (pool_address) pool_address,
                        tvl
                    FROM tvl_measurements
                    WHERE chain_id = $1
                        AND block_timestamp > $2
                        AND block_timestamp <= $3
                        AND tvl >= $4
                    ORDER BY pool_address,
                        block_timestamp DESC
                ) ltvl ON p.address = ltvl.pool_address
            WHERE p.chain_id = $1
                AND p.amm = $5
            ORDER BY ltvl.tvl DESC",
        )
        .bind::<Numeric, _>(&chain_id)
        .bind::<Timestamp, _>(lower_timestamp_limit.naive_utc())
        .bind::<Timestamp, _>(upper_timestamp_limit.naive_utc())
        .bind::<Numeric, _>(min_tvl_usd)
        .bind::<Text, _>(amm)
        .load::<RawPoolInfo>(&mut connection)
        .await
        .map_err(GetPoolInfosError::Fetch)?;

        let mut pool_infos = vec![];
        for raw_pool_info in raw_pool_infos.into_iter() {
            pool_infos.push(PoolInfo {
                address: raw_pool_info.address,
                fee: raw_pool_info.fee.with_scale(SCALE_4),
                tvl: raw_pool_info.tvl.with_scale(SCALE_2),
                token0: Token {
                    address: raw_pool_info.token0_address,
                    symbol: raw_pool_info.token0_symbol,
                    name: raw_pool_info.token0_name,
                    decimals: raw_pool_info.token0_decimals,
                },
                token1: Token {
                    address: raw_pool_info.token1_address,
                    symbol: raw_pool_info.token1_symbol,
                    name: raw_pool_info.token1_name,
                    decimals: raw_pool_info.token1_decimals,
                },
            })
        }

        Ok(pool_infos)
    }

    pub async fn get_campaign_infos(
        &self,
        chain_id: Option<BigUint>,
        amm: Option<String>,
        status: Option<CampaignStatus>,
        stale_measurements_limit: Duration,
    ) -> Result<Vec<CampaignInfo>, GetCampaignInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetCampaignInfosError::Connect)?;

        let now = Utc::now().naive_utc();
        let upper_timestamp_limit = now;
        let lower_timestamp_limit = upper_timestamp_limit - stale_measurements_limit;

        let mut dynamic_params_index = 2;

        let mut query = sql_query(format!(
            "WITH timed_price_measurements AS (
                SELECT DISTINCT ON (chain_id, token_address) chain_id,
                    token_address,
                    price
                FROM token_price_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    token_address,
                    block_timestamp DESC
            ),
            timed_tvl_measurements AS (
                SELECT DISTINCT ON (chain_id, pool_address) chain_id,
                    pool_address,
                    tvl
                FROM tvl_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    pool_address,
                    block_timestamp DESC
            )
            SELECT c.chain_id,
                c.id,
                c.from,
                c.to,
                c.created_at,
                c.snapshotted_at,
                p.address AS pool_address,
                p.fee as pool_fee,
                p.amm AS amm,
                t0.address AS token0_address,
                t0.symbol AS token0_symbol,
                t0.name AS token0_name,
                t0.decimals AS token0_decimals,
                t1.address AS token1_address,
                t1.symbol AS token1_symbol,
                t1.name AS token1_name,
                t1.decimals AS token1_decimals,
                r.amount AS reward_amount,
                rt.address AS reward_address,
                rt.symbol AS reward_symbol,
                rt.name AS reward_name,
                rt.decimals AS reward_decimals,
                tpm.price AS reward_usd_price,
                ttm.tvl AS pool_usd_tvl,
                s.body as specification
            FROM campaigns c
                JOIN pools p ON c.chain_id = p.chain_id
                AND c.pool_address = p.address
                JOIN tokens t0 ON p.chain_id = t0.chain_id
                AND p.token0_address = t0.address
                JOIN tokens t1 ON p.chain_id = t1.chain_id
                AND p.token1_address = t1.address
                JOIN rewards r ON r.chain_id = c.chain_id
                AND c.id = r.campaign_id
                JOIN tokens rt ON r.chain_id = rt.chain_id
                AND r.token_address = rt.address
                LEFT JOIN timed_price_measurements tpm ON r.chain_id = tpm.chain_id
                AND r.token_address = tpm.token_address
                LEFT JOIN timed_tvl_measurements ttm ON p.chain_id = ttm.chain_id
                AND p.address = ttm.pool_address
                LEFT JOIN specifications s ON c.chain_id = s.chain_id
                AND c.id = s.campaign_id
            WHERE c.valid = true{}{}{}",
            if chain_id.is_some() {
                dynamic_params_index += 1;
                format!(" AND c.chain_id = ${dynamic_params_index}")
            } else {
                "".into()
            },
            if amm.is_some() {
                dynamic_params_index += 1;
                format!(" AND p.amm = ${dynamic_params_index}")
            } else {
                "".into()
            },
            if let Some(status) = &status {
                dynamic_params_index += 1;
                match status {
                    CampaignStatus::Upcoming => format!(" AND c.from > ${dynamic_params_index}"),
                    CampaignStatus::Active => format!(" AND c.from <= ${dynamic_params_index} AND c.to >= ${dynamic_params_index}"),
                    CampaignStatus::Expired => format!(" AND c.to < ${dynamic_params_index}"),
                }
            } else {
                "".into()
            }
        ))
        .bind::<Timestamp, _>(lower_timestamp_limit)
        .bind::<Timestamp, _>(upper_timestamp_limit)
        .into_boxed();

        if let Some(chain_id) = chain_id {
            query = query.bind::<Numeric, _>(chain_id);
        }

        if let Some(amm) = amm {
            query = query.bind::<Text, _>(amm);
        }

        if status.is_some() {
            query = query.bind::<Timestamp, _>(now)
        }

        let raw_campaign_infos = query
            .load::<RawCampaignInfo>(&mut connection)
            .await
            .map_err(GetCampaignInfosError::Fetch)?;

        let campaigns = process_raw_campaigns(raw_campaign_infos);

        Ok(campaigns.into_values().collect::<Vec<CampaignInfo>>())
    }

    pub async fn get_specific_campaign_infos(
        &self,
        filters: Vec<(BigUint, Bytes32)>,
        stale_measurements_limit: Duration,
    ) -> Result<Vec<CampaignInfo>, GetCampaignInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetCampaignInfosError::Connect)?;

        let upper_timestamp_limit = Utc::now();
        let lower_timestamp_limit = upper_timestamp_limit - stale_measurements_limit;

        let (chain_ids, campaign_ids) = filters.into_iter().fold(
            (vec![], vec![]),
            |(mut chain_ids, mut campaign_ids), (chain_id, campaign_id)| {
                chain_ids.push(chain_id);
                campaign_ids.push(campaign_id);

                (chain_ids, campaign_ids)
            },
        );

        let query = sql_query(
            "WITH timed_price_measurements AS (
                SELECT DISTINCT ON (chain_id, token_address) chain_id,
                    token_address,
                    price
                FROM token_price_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    token_address,
                    block_timestamp DESC
            ),
            timed_tvl_measurements AS (
                SELECT DISTINCT ON (chain_id, pool_address) chain_id,
                    pool_address,
                    tvl
                FROM tvl_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    pool_address,
                    block_timestamp DESC
            )
            SELECT c.chain_id,
                c.id,
                c.from,
                c.to,
                c.created_at,
                c.snapshotted_at,
                p.address AS pool_address,
                p.fee as pool_fee,
                p.amm AS amm,
                t0.address AS token0_address,
                t0.symbol AS token0_symbol,
                t0.name AS token0_name,
                t0.decimals AS token0_decimals,
                t1.address AS token1_address,
                t1.symbol AS token1_symbol,
                t1.name AS token1_name,
                t1.decimals AS token1_decimals,
                r.amount AS reward_amount,
                rt.address AS reward_address,
                rt.symbol AS reward_symbol,
                rt.name AS reward_name,
                rt.decimals AS reward_decimals,
                tpm.price AS reward_usd_price,
                ttm.tvl AS pool_usd_tvl,
                s.body as specification
            FROM campaigns c
                JOIN pools p ON c.chain_id = p.chain_id
                AND c.pool_address = p.address
                JOIN tokens t0 ON p.chain_id = t0.chain_id
                AND p.token0_address = t0.address
                JOIN tokens t1 ON p.chain_id = t1.chain_id
                AND p.token1_address = t1.address
                JOIN rewards r ON r.chain_id = c.chain_id
                AND c.id = r.campaign_id
                JOIN tokens rt ON r.chain_id = rt.chain_id
                AND r.token_address = rt.address
                LEFT JOIN timed_price_measurements tpm ON r.chain_id = tpm.chain_id
                AND r.token_address = tpm.token_address
                LEFT JOIN timed_tvl_measurements ttm ON p.chain_id = ttm.chain_id
                AND p.address = ttm.pool_address
                LEFT JOIN specifications s ON c.chain_id = s.chain_id
                AND c.id = s.campaign_id
            WHERE c.valid = true
                AND (c.chain_id, c.id) IN (SELECT UNNEST($3::numeric[]), UNNEST($4::bytea[]))",
        )
        .bind::<Timestamp, _>(lower_timestamp_limit.naive_utc())
        .bind::<Timestamp, _>(upper_timestamp_limit.naive_utc())
        .bind::<Array<Numeric>, _>(chain_ids)
        .bind::<Array<Bytea>, _>(campaign_ids);

        let raw_campaign_infos = query
            .load::<RawCampaignInfo>(&mut connection)
            .await
            .map_err(GetCampaignInfosError::Fetch)?;

        let campaigns = process_raw_campaigns(raw_campaign_infos);

        Ok(campaigns.into_values().collect::<Vec<CampaignInfo>>())
    }

    pub async fn get_campaign_info(
        &self,
        chain_id: &BigUint,
        id: &Bytes32,
        stale_measurements_limit: Duration,
    ) -> Result<CampaignInfo, GetCampaignInfoError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetCampaignInfoError::Connect)?;

        let upper_timestamp_limit = Utc::now();
        let lower_timestamp_limit = upper_timestamp_limit - stale_measurements_limit;

        let raw_campaign_infos = sql_query(
            "WITH timed_price_measurements AS (
                SELECT DISTINCT ON (chain_id, token_address) chain_id,
                    token_address,
                    price
                FROM token_price_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    token_address,
                    block_timestamp DESC
            ),
            timed_tvl_measurements AS (
                SELECT DISTINCT ON (chain_id, pool_address) chain_id,
                    pool_address,
                    tvl
                FROM tvl_measurements
                WHERE block_timestamp > $1
                    AND block_timestamp <= $2
                ORDER BY chain_id,
                    pool_address,
                    block_timestamp DESC
            )
            SELECT c.chain_id,
                c.id,
                c.from,
                c.to,
                c.created_at,
                c.snapshotted_at,
                p.address AS pool_address,
                p.fee as pool_fee,
                p.amm AS amm,
                t0.address AS token0_address,
                t0.symbol AS token0_symbol,
                t0.name AS token0_name,
                t0.decimals AS token0_decimals,
                t1.address AS token1_address,
                t1.symbol AS token1_symbol,
                t1.name AS token1_name,
                t1.decimals AS token1_decimals,
                r.amount AS reward_amount,
                rt.address AS reward_address,
                rt.symbol AS reward_symbol,
                rt.name AS reward_name,
                rt.decimals AS reward_decimals,
                tpm.price AS reward_usd_price,
                ttm.tvl AS pool_usd_tvl,
                s.body as specification
            FROM campaigns c
                JOIN pools p ON c.chain_id = p.chain_id
                AND c.pool_address = p.address
                JOIN tokens t0 ON p.chain_id = t0.chain_id
                AND p.token0_address = t0.address
                JOIN tokens t1 ON p.chain_id = t1.chain_id
                AND p.token1_address = t1.address
                JOIN rewards r ON r.chain_id = c.chain_id
                AND c.id = r.campaign_id
                JOIN tokens rt ON r.chain_id = rt.chain_id
                AND r.token_address = rt.address
                LEFT JOIN timed_price_measurements tpm ON r.chain_id = tpm.chain_id
                AND r.token_address = tpm.token_address
                LEFT JOIN timed_tvl_measurements ttm ON p.chain_id = ttm.chain_id
                AND p.address = ttm.pool_address
                LEFT JOIN specifications s ON c.chain_id = s.chain_id
                AND c.id = s.campaign_id
            WHERE c.valid = true 
                AND c.chain_id = $3
                AND c.id = $4",
        )
        .bind::<Timestamp, _>(lower_timestamp_limit.naive_utc())
        .bind::<Timestamp, _>(upper_timestamp_limit.naive_utc())
        .bind::<Numeric, _>(chain_id)
        .bind::<Bytea, _>(id)
        .load::<RawCampaignInfo>(&mut connection)
        .await
        .map_err(GetCampaignInfoError::Fetch)?;

        let mut campaigns = process_raw_campaigns(raw_campaign_infos);
        let campaign = campaigns
            .remove(id)
            .ok_or(GetCampaignInfoError::NotFound(*id, chain_id.clone()))?;

        Ok(campaign)
    }

    pub async fn get_claim_infos(
        &self,
        user: Address,
        chain_id: Option<&BigUint>,
        amm: Option<&String>,
        pool: Option<&Address>,
    ) -> Result<Vec<ClaimInfo>, GetClaimInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetClaimInfosError::Connect)?;

        let mut query = claims::table
            .inner_join(
                tokens::table.on(claims::chain_id
                    .eq(tokens::chain_id)
                    .and(claims::token_address.eq(tokens::address))),
            )
            .inner_join(
                campaigns::table.on(claims::chain_id
                    .eq(campaigns::chain_id)
                    .and(claims::campaign_id.eq(campaigns::id))),
            )
            .inner_join(
                pools::table.on(campaigns::chain_id
                    .eq(pools::chain_id)
                    .and(campaigns::pool_address.eq(pools::address))),
            )
            .filter(claims::account.eq(user))
            .into_boxed();

        if let Some(chain_id) = chain_id {
            query = query.filter(claims::chain_id.eq(chain_id));
        }

        if let Some(amm) = amm {
            query = query.filter(pools::amm.eq(amm));
        }

        if let Some(pool) = pool {
            query = query.filter(pools::address.eq(pool));
        }

        let claims_and_tokens: Vec<(Claim, DbToken)> = query
            .select((Claim::as_select(), DbToken::as_select()))
            .load(&mut connection)
            .await
            .map_err(GetClaimInfosError::Fetch)?;

        let campaign_ids = claims_and_tokens
            .iter()
            .map(|(claim, _)| claim.campaign_id)
            .collect::<HashSet<Bytes32>>();

        let merkle_trees: Vec<MerkleTree> = merkle_trees::table
            .filter(merkle_trees::campaign_id.eq_any(campaign_ids))
            .select(MerkleTree::as_select())
            .load(&mut connection)
            .await
            .map_err(GetClaimInfosError::Fetch)?;

        let merkle_trees_by_campaign_id = merkle_trees.into_iter().fold(
            HashMap::<Bytes32, MerkleTree>::new(),
            |mut map, merkle_tree| {
                map.insert(merkle_tree.campaign_id, merkle_tree);
                map
            },
        );

        let mut claim_infos = vec![];
        for (claim, token) in claims_and_tokens.into_iter() {
            let merkle_tree = merkle_trees_by_campaign_id
                .get(&claim.campaign_id)
                .ok_or(GetClaimInfosError::NoMerkleTree(claim.campaign_id))?;
            let proof = merkle_tree
                .data
                .proof(&claim)
                .map_err(|err| GetClaimInfosError::Proof(claim.campaign_id, err))?;

            claim_infos.push(ClaimInfo {
                chain_id: claim.chain_id,
                campaign_id: claim.campaign_id,
                token: Token {
                    address: token.address,
                    symbol: token.symbol,
                    name: token.name,
                    decimals: token.decimals,
                },
                amount: claim.amount,
                proof,
            });
        }

        Ok(claim_infos)
    }

    pub async fn get_priced_token_infos(
        &self,
        chain_id: &BigUint,
        addresses: HashSet<Address>,
        stale_measurements_limit: Duration,
    ) -> Result<Vec<PricedTokenInfo>, GetPricedTokenInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetPricedTokenInfosError::Connect)?;

        let upper_timestamp_limit = Utc::now();
        let lower_timestamp_limit = upper_timestamp_limit - stale_measurements_limit;

        let raw_priced_token_infos = sql_query(
            "SELECT DISTINCT ON (t.chain_id, t.address) t.chain_id,
                t.address,
                t.symbol,
                t.name,
                t.decimals,
                tpm.price
            FROM tokens t
                JOIN token_price_measurements tpm ON t.chain_id = tpm.chain_id
                AND t.address = tpm.token_address
            WHERE tpm.block_timestamp > $1
                AND tpm.block_timestamp <= $2
                AND t.chain_id = $3
                AND t.address IN (SELECT UNNEST($4::bytea[]))   
            ORDER BY t.chain_id, t.address, tpm.block_timestamp DESC",
        )
        .bind::<Timestamp, _>(lower_timestamp_limit.naive_utc())
        .bind::<Timestamp, _>(upper_timestamp_limit.naive_utc())
        .bind::<Numeric, _>(chain_id)
        .bind::<Array<Bytea>, _>(addresses.into_iter().collect::<Vec<Address>>())
        .load::<RawPricedTokenInfo>(&mut connection)
        .await
        .map_err(GetPricedTokenInfosError::Fetch)?;

        let mut priced_token_infos = vec![];
        for raw_priced_token_info in raw_priced_token_infos.into_iter() {
            priced_token_infos.push(PricedTokenInfo {
                address: raw_priced_token_info.address,
                symbol: raw_priced_token_info.symbol,
                name: raw_priced_token_info.name,
                decimals: raw_priced_token_info.decimals,
                price: raw_priced_token_info.price,
            });
        }

        Ok(priced_token_infos)
    }

    pub async fn get_unpriced_token_infos(
        &self,
        chain_id: &BigUint,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, Token>, GetUnpricedTokenInfosError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetUnpricedTokenInfosError::Connect)?;

        let raw_unpriced_token_infos = tokens::table
            .filter(
                tokens::chain_id
                    .eq(chain_id)
                    .and(tokens::address.eq_any(addresses)),
            )
            .select(DbToken::as_select())
            .load(&mut connection)
            .await
            .map_err(GetUnpricedTokenInfosError::Fetch)?;

        let mut unpriced_token_infos = HashMap::new();
        for raw_unpriced_token_info in raw_unpriced_token_infos.into_iter() {
            unpriced_token_infos.insert(
                raw_unpriced_token_info.address,
                Token {
                    address: raw_unpriced_token_info.address,
                    symbol: raw_unpriced_token_info.symbol,
                    name: raw_unpriced_token_info.name,
                    decimals: raw_unpriced_token_info.decimals,
                },
            );
        }

        Ok(unpriced_token_infos)
    }

    pub async fn get_reimboursement_infos(
        &self,
        chain_id_campaign_id_tuples: Vec<(BigUint, Bytes32)>,
    ) -> Result<Vec<ClaimInfo>, GetReimboursementInfosError> {
        if chain_id_campaign_id_tuples.is_empty() {
            return Ok(vec![]);
        }

        let mut chain_id_campaign_id_tuples_iter = chain_id_campaign_id_tuples.into_iter();
        let (chain_id, campaign_id) = chain_id_campaign_id_tuples_iter.next().unwrap();
        let mut condition: Box<dyn BoxableExpression<_, _, SqlType = diesel::sql_types::Bool>> =
            Box::new(
                claims::chain_id
                    .eq(chain_id)
                    .and(claims::campaign_id.eq(campaign_id)),
            );
        for (chain_id, campaign_id) in chain_id_campaign_id_tuples_iter {
            condition = Box::new(
                condition.or(claims::chain_id
                    .eq(chain_id)
                    .and(claims::campaign_id.eq(campaign_id))),
            );
        }

        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetReimboursementInfosError::Connect)?;

        let reimboursements_and_tokens = claims::table
            .inner_join(
                tokens::table.on(claims::chain_id
                    .eq(tokens::chain_id)
                    .and(claims::token_address.eq(tokens::address))),
            )
            .filter(claims::account.eq(Address::zero()).and(condition))
            .select((Claim::as_select(), DbToken::as_select()))
            .load(&mut connection)
            .await
            .map_err(GetReimboursementInfosError::Fetch)?;

        let campaign_ids = reimboursements_and_tokens
            .iter()
            .map(|(reimboursement, _)| reimboursement.campaign_id)
            .collect::<HashSet<Bytes32>>();

        let merkle_trees: Vec<MerkleTree> = merkle_trees::table
            .filter(merkle_trees::campaign_id.eq_any(campaign_ids))
            .select(MerkleTree::as_select())
            .load(&mut connection)
            .await
            .map_err(GetReimboursementInfosError::Fetch)?;

        let merkle_trees_by_campaign_id = merkle_trees.into_iter().fold(
            HashMap::<Bytes32, MerkleTree>::new(),
            |mut map, merkle_tree| {
                map.insert(merkle_tree.campaign_id, merkle_tree);
                map
            },
        );

        let mut reimboursement_infos = vec![];
        for (reimboursement, token) in reimboursements_and_tokens.into_iter() {
            let merkle_tree = merkle_trees_by_campaign_id
                .get(&reimboursement.campaign_id)
                .ok_or(GetReimboursementInfosError::NoMerkleTree(
                    reimboursement.campaign_id,
                ))?;
            let proof = merkle_tree.data.proof(&reimboursement).map_err(|err| {
                GetReimboursementInfosError::Proof(reimboursement.campaign_id, err)
            })?;

            reimboursement_infos.push(ClaimInfo {
                chain_id: reimboursement.chain_id,
                campaign_id: reimboursement.campaign_id,
                token: Token {
                    address: token.address,
                    symbol: token.symbol,
                    name: token.name,
                    decimals: token.decimals,
                },
                amount: reimboursement.amount,
                proof,
            });
        }

        Ok(reimboursement_infos)
    }
}

pub fn process_raw_campaigns(
    raw_campaign_infos: Vec<RawCampaignInfo>,
) -> HashMap<Bytes32, CampaignInfo> {
    let mut campaigns = HashMap::new();
    for raw_campaign_info in raw_campaign_infos.into_iter() {
        let entry = campaigns
            .entry(raw_campaign_info.id)
            .or_insert_with(|| CampaignInfo {
                chain_id: raw_campaign_info.chain_id,
                id: raw_campaign_info.id,
                from: raw_campaign_info.from.and_utc().timestamp(),
                to: raw_campaign_info.to.and_utc().timestamp(),
                created_at: raw_campaign_info.created_at.and_utc().timestamp(),
                snapshotted_at: raw_campaign_info
                    .snapshotted_at
                    .map(|ts| ts.and_utc().timestamp()),
                pool: PoolInfoWithAmm {
                    address: raw_campaign_info.pool_address,
                    amm: raw_campaign_info.amm,
                    token0: Token {
                        address: raw_campaign_info.token0_address,
                        symbol: raw_campaign_info.token0_symbol,
                        name: raw_campaign_info.token0_name,
                        decimals: raw_campaign_info.token0_decimals,
                    },
                    token1: Token {
                        address: raw_campaign_info.token1_address,
                        symbol: raw_campaign_info.token1_symbol,
                        name: raw_campaign_info.token1_name,
                        decimals: raw_campaign_info.token1_decimals,
                    },
                    fee: raw_campaign_info.pool_fee.with_scale(SCALE_4),
                    tvl: raw_campaign_info
                        .pool_usd_tvl
                        .map(|tvl| tvl.with_scale(SCALE_2)),
                },
                specification: raw_campaign_info.specification,
                rewards: vec![],
            });

        entry.rewards.push(RewardWithUsdPrice {
            address: raw_campaign_info.reward_address,
            symbol: raw_campaign_info.reward_symbol,
            name: raw_campaign_info.reward_name,
            decimals: raw_campaign_info.reward_decimals,
            amount: raw_campaign_info.reward_amount,
            usd_price: raw_campaign_info
                .reward_usd_price
                .map(|tvl| tvl.with_scale(SCALE_2)),
        });
    }

    campaigns
}
