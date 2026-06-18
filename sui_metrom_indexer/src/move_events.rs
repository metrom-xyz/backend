use serde::Deserialize;

pub const METROM_MODULE: &str = "metrom";

#[derive(Deserialize)]
pub struct CreateRewardsCampaign {
    pub id: Vec<u8>,
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: u32,
    pub data: Vec<u8>,
    pub specification_hash: Option<Vec<u8>>,
    pub reward_token: String,
    pub reward_amount: u64,
    pub reward_fee: u64,
}

#[derive(Deserialize)]
pub struct CreatePointsCampaign {
    pub id: Vec<u8>,
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: u32,
    pub data: Vec<u8>,
    pub specification_hash: Option<Vec<u8>>,
    pub points: u64,
    // Decoded to consume the BCS payload but intentionally not persisted
    pub _fee_token: String,
    pub _fee: u64,
}

#[derive(Deserialize)]
pub struct DistributeReward {
    pub campaign_id: Vec<u8>,
    pub root: Vec<u8>,
    pub data_hash: Vec<u8>,
}

#[derive(Deserialize)]
pub struct SetMinimumRewardTokenRate {
    pub token: String,
    pub minimum_rate: u64,
}

#[derive(Deserialize)]
pub struct SetMinimumFeeTokenRate {
    pub token: String,
    pub minimum_rate: u64,
}

#[derive(Deserialize)]
pub struct ClaimReward {
    pub campaign_id: Vec<u8>,
    pub token: String,
    pub amount: u64,
    pub receiver: [u8; 32],
}

#[derive(Deserialize)]
pub struct AcceptCampaignOwnership {
    pub campaign_id: Vec<u8>,
    pub owner: [u8; 32],
}
