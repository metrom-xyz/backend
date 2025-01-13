pub mod amm;
pub mod merkle_tree;
pub mod specification;
pub mod stablecoin;
pub mod tx;

use chrono::NaiveDateTime;

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: i64,
    pub timestamp: NaiveDateTime,
}
