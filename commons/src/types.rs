pub mod merkle_tree;
pub mod specification;
pub mod tx;
pub mod amm;

use chrono::NaiveDateTime;

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: i64,
    pub timestamp: NaiveDateTime,
}
