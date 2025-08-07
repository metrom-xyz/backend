pub mod address;
pub mod amm;
pub mod amm_pool_id;
pub mod amm_pool_id_algorithm;
pub mod amm_pool_liquidity_type;
pub mod campaign_kind;
pub mod chain_type;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod merkle_tree;
pub mod positions;
pub mod specification;
pub mod updates;

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

fn serialize_i64_as_str<S>(x: &i64, s: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    s.serialize_str(&x.to_string())
}

fn deserialize_i64_from_str<'de, D>(d: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use std::str::FromStr;
    let s = String::deserialize(d)?;
    i64::from_str(&s).map_err(serde::de::Error::custom)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlockNumberAndTimestamp {
    #[serde(
        serialize_with = "serialize_i64_as_str",
        deserialize_with = "deserialize_i64_from_str"
    )]
    pub number: i64,
    pub timestamp: NaiveDateTime,
}

#[cfg(test)]
mod test {
    use chrono::DateTime;

    use super::*;

    #[test]
    fn test_serde_block_number_and_timestamp() {
        let block = BlockNumberAndTimestamp {
            number: 1,
            timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
        };

        assert_eq!(
            serde_json::to_string(&block).unwrap(),
            "{\"number\":\"1\",\"timestamp\":\"1970-01-01T00:00:00\"}"
        );

        assert_eq!(
            serde_json::from_str::<BlockNumberAndTimestamp>(
                "{\"number\":\"1\",\"timestamp\":\"1970-01-01T00:00:00\"}"
            )
            .unwrap(),
            block
        );

        // we just check that this doesn't fail
        serde_json::from_str::<BlockNumberAndTimestamp>(
            "{\"number\":\"500338645\",\"timestamp\":\"2025-08-07T07:19:15\"}",
        )
        .unwrap();
    }
}
