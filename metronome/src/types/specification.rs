use metrom_commons::types::Address;
use serde::Deserialize;
use thiserror::Error;

const MAX_WHITELIST_LENGTH: usize = 20;
const MAX_BLACKLIST_LENGTH: usize = 20;

#[derive(Error, Debug)]
pub enum ValidateSpecificationError {
    #[error("The given whitelist has {0} elements, {MAX_WHITELIST_LENGTH} is the maximum allowed")]
    WhitelistTooLong(usize),
    #[error("The given blacklist has {0} elements, {MAX_BLACKLIST_LENGTH} is the maximum allowed")]
    BlacklistTooLong(usize),
}

#[derive(Deserialize, Debug, PartialEq)]
pub struct Specification {
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

#[derive(Deserialize, Debug, PartialEq)]
pub struct ValidatedSpecification {
    pub whitelist: Vec<Address>,
    pub blacklist: Vec<Address>,
}

impl Specification {
    pub fn validate(self) -> Result<ValidatedSpecification, ValidateSpecificationError> {
        let mut validated_whitelist = vec![];
        let mut validated_blacklist = vec![];

        if let Some(whitelist) = self.whitelist {
            let whitelist_len = whitelist.len();
            if whitelist_len > 0 {
                if whitelist_len > MAX_WHITELIST_LENGTH {
                    Err(ValidateSpecificationError::WhitelistTooLong(whitelist_len))?;
                }
                validated_whitelist = whitelist;
            }
        } else if let Some(blacklist) = self.blacklist {
            let blacklist_len = blacklist.len();
            if blacklist_len > 0 {
                if blacklist_len > MAX_WHITELIST_LENGTH {
                    Err(ValidateSpecificationError::WhitelistTooLong(blacklist_len))?;
                }
                validated_blacklist = blacklist;
            }
        }

        Ok(ValidatedSpecification {
            whitelist: validated_whitelist,
            blacklist: validated_blacklist,
        })
    }
}
