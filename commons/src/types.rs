pub mod amm;
pub mod amm_pool_id;
pub mod amm_pool_id_algorithm;
pub mod amm_pool_liquidity_type;
pub mod campaign_kind;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod merkle_tree;
pub mod positions;
pub mod specification;
pub mod tx;
pub mod updates;

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightBlock {
    pub number: i64,
    pub timestamp: NaiveDateTime,
}
