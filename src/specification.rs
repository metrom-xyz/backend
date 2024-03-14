use std::{
    cmp::Ordering,
    fmt::Debug,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

fn deserialize_unix_timestamp<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<SystemTime, D::Error> {
    let timestamp: u64 = Deserialize::deserialize(deserializer)?;
    Ok(UNIX_EPOCH + Duration::from_secs(timestamp))
}

#[derive(Serialize, Deserialize, Debug, ToSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Specification {
    #[serde(deserialize_with = "deserialize_unix_timestamp")]
    from: SystemTime,
    #[serde(deserialize_with = "deserialize_unix_timestamp")]
    to: SystemTime,
    amm: String,
    pool: String,
}

impl Specification {
    // FIXME: properly implement this, also check for valid amm
    pub fn is_valid(&self) -> bool {
        return self.from.cmp(&self.to) == Ordering::Less;
    }
}

#[cfg(test)]
mod test {
    use std::time::{Duration, UNIX_EPOCH};

    use serde_json::error::Category;

    use super::Specification;

    #[test]
    fn deserialize_tvl() {
        // just gibberish
        assert!(serde_json::from_str::<Specification>("foo").is_err());

        // random json
        assert_eq!(
            serde_json::from_str::<Specification>(r#"{"foo:"bar"}"#)
                .unwrap_err()
                .classify(),
            Category::Syntax
        );

        // valid json, no amm
        assert_eq!(
            serde_json::from_str::<Specification>(r#"{"from":10,"to":11,"pool":"bar"}"#)
                .unwrap_err()
                .classify(),
            Category::Data
        );

        // valid json
        assert_eq!(
            serde_json::from_str::<Specification>(
                r#"{"from":10,"to":11,"pool":"bar","amm":"baz"}"#
            )
            .unwrap(),
            Specification {
                from: UNIX_EPOCH + Duration::from_secs(10),
                to: UNIX_EPOCH + Duration::from_secs(11),
                pool: "bar".to_owned(),
                amm: "baz".to_owned(),
            }
        );
    }
}
