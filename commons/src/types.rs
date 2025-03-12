pub mod amm;
pub mod campaign_kind;
pub mod liquity_v2;
pub mod merkle_tree;
pub mod amm_pool_id;
pub mod specification;
pub mod tx;

use chrono::NaiveDateTime;

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: i64,
    pub timestamp: NaiveDateTime,
}
