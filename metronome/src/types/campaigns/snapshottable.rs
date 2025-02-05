use alloy::primitives::B256;
use chrono::NaiveDateTime;

use super::processable::Reward;

#[derive(Debug)]
pub struct SnapshottableCampaign {
    pub id: B256,
    pub valid: bool,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub rewards: Vec<Reward>,
}
