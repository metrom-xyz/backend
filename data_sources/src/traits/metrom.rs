use std::collections::HashSet;

use alloy::primitives::{B256, Bytes, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address};

use crate::traits::DataSource;

#[derive(Debug)]
pub struct IndexedReward {
    pub token: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub enum IndexedCampaignDistributables {
    Rewards(Vec<IndexedReward>),
    Points(U256),
}

#[derive(Debug)]
pub struct IndexedCampaign {
    pub id: B256,
    pub created_at: NaiveDateTime,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: u32,
    pub data: Bytes,
    pub specification_hash: Option<B256>,
    pub distributables: IndexedCampaignDistributables,
}

#[derive(Debug)]
pub struct WhitelistedToken {
    pub address: Address,
    pub minimum_rate: U256,
}

#[derive(Debug)]
pub enum ActivityTransactionId {
    Hash(B256),
    Numeric(U256),
}

#[derive(Debug)]
pub struct ActivityTransaction {
    pub id: ActivityTransactionId,
    pub timestamp: NaiveDateTime,
}

#[derive(Debug)]
pub struct ClaimReward {
    pub token_address: Address,
    pub amount: U256,
    pub receiver: Address,
}

#[derive(Debug)]
pub enum ActivitiesPayload {
    ClaimReward(ClaimReward),
    CreateCampaign(B256),
}

#[derive(Debug)]
pub struct Activity {
    pub id: Bytes,
    pub transaction: ActivityTransaction,
    pub payload: ActivitiesPayload,
}

#[derive(Debug)]
pub struct DataHash {
    pub timestamp: NaiveDateTime,
    pub data_hash: B256,
}

#[async_trait::async_trait]
pub trait MetromDataSource: DataSource {
    async fn fetch_metrom_deployment_block(&self) -> anyhow::Result<BlockNumberAndTimestamp>;

    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: i64,
        to_block: i64,
    ) -> anyhow::Result<Vec<IndexedCampaign>>;

    async fn fetch_whitelisted_reward_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>>;

    async fn fetch_whitelisted_fee_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>>;

    async fn fetch_activities(
        &self,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Activity>>;

    async fn fetch_campaign_ids_by_owner(&self, address: Address) -> anyhow::Result<Vec<B256>>;

    async fn fetch_data_hashes_in_range(
        &self,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<DataHash>>;

    async fn fetch_claim_accounts(&self) -> anyhow::Result<HashSet<Address>>;
}

mockall::mock! {
    pub Metrom {}

    #[async_trait::async_trait]
    impl MetromDataSource for Metrom {
        async fn fetch_metrom_deployment_block(&self) -> anyhow::Result<BlockNumberAndTimestamp>;

        async fn fetch_new_campaigns_in_blocks_range(
            &self,
            from_block: i64,
            to_block: i64,
        ) -> anyhow::Result<Vec<IndexedCampaign>>;

        async fn fetch_whitelisted_reward_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>>;

        async fn fetch_whitelisted_fee_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>>;

        async fn fetch_activities(
            &self,
            address: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Activity>>;

        async fn fetch_campaign_ids_by_owner(&self, address: Address) -> anyhow::Result<Vec<B256>>;

        async fn fetch_data_hashes_in_range(
            &self,
            campaign_id: B256,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<DataHash>>;

        async fn fetch_claim_accounts(&self) -> anyhow::Result<HashSet<Address>>;
    }

    #[async_trait::async_trait]
    impl DataSource for Metrom {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
