use std::collections::HashSet;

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
    #[error("The given specification has no fields")]
    Empty,
}

#[derive(Deserialize, Debug, PartialEq)]
pub struct Specification {
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

#[derive(Deserialize, Debug, PartialEq)]
pub struct ValidatedSpecification {
    pub whitelist: Option<HashSet<Address>>,
    pub blacklist: Option<HashSet<Address>>,
}

impl Specification {
    pub fn validate(self) -> Result<ValidatedSpecification, ValidateSpecificationError> {
        let mut validated_whitelist = None;
        let mut validated_blacklist = None;

        if let Some(whitelist) = self.whitelist {
            let whitelist_len = whitelist.len();
            if whitelist_len > 0 {
                if whitelist_len > MAX_WHITELIST_LENGTH {
                    Err(ValidateSpecificationError::WhitelistTooLong(whitelist_len))?;
                }
                validated_whitelist = Some(whitelist.into_iter().collect());
            }
        } else if let Some(blacklist) = self.blacklist {
            let blacklist_len = blacklist.len();
            if blacklist_len > 0 {
                if blacklist_len > MAX_BLACKLIST_LENGTH {
                    Err(ValidateSpecificationError::BlacklistTooLong(blacklist_len))?;
                }
                validated_blacklist = Some(blacklist.into_iter().collect());
            }
        }

        if validated_whitelist.is_none() && validated_blacklist.is_none() {
            Err(ValidateSpecificationError::Empty)?;
        }

        Ok(ValidatedSpecification {
            whitelist: validated_whitelist,
            blacklist: validated_blacklist,
        })
    }
}

// #[cfg(test)]
// mod test {
//     use super::*;

//     #[test]
//     fn test_validate() {
//         // no fields
//         assert!(Specification {
//             whitelist: None,
//             blacklist: None
//         }
//         .validate()
//         .is_err_and(|err| matches!(err, ValidateSpecificationError::Empty)));

//         // whitelist too long
//         let whitelist_len = MAX_WHITELIST_LENGTH + 1;
//         assert!(Specification {
//             whitelist: Some(vec![Address::random(); whitelist_len]),
//             blacklist: None
//         }
//         .validate()
//         .is_err_and(|err| matches!(
//             err,
//             ValidateSpecificationError::WhitelistTooLong(whitelist_len)
//         )));

//         // blacklist too long
//         let blacklist_len = MAX_BLACKLIST_LENGTH + 1;
//         assert!(Specification {
//             whitelist: None,
//             blacklist: Some(vec![Address::random(); blacklist_len]),
//         }
//         .validate()
//         .is_err_and(|err| matches!(
//             err,
//             ValidateSpecificationError::BlacklistTooLong(blacklist_len)
//         )));

//         // whitelist with duplicates
//         let address = Address::random();
//         let mut expected_whitelist = HashSet::new();
//         expected_whitelist.insert(address);

//         assert_eq!(
//             Specification {
//                 whitelist: Some(vec![address, address]),
//                 blacklist: None
//             }
//             .validate()
//             .unwrap(),
//             ValidatedSpecification {
//                 whitelist: Some(expected_whitelist),
//                 blacklist: None
//             }
//         );

//         // blacklist with duplicates
//         let address = Address::random();
//         let mut expected_blacklist = HashSet::new();
//         expected_blacklist.insert(address);

//         assert_eq!(
//             Specification {
//                 whitelist: None,
//                 blacklist: Some(vec![address, address])
//             }
//             .validate()
//             .unwrap(),
//             ValidatedSpecification {
//                 whitelist: None,
//                 blacklist: Some(expected_blacklist)
//             }
//         );

//         // valid whitelist
//         let address = Address::random();
//         let mut expected_whitelist = HashSet::new();
//         expected_whitelist.insert(address);

//         assert_eq!(
//             Specification {
//                 whitelist: Some(vec![address]),
//                 blacklist: None
//             }
//             .validate()
//             .unwrap(),
//             ValidatedSpecification {
//                 whitelist: Some(expected_whitelist),
//                 blacklist: None
//             }
//         );

//         // valid blacklist
//         let address = Address::random();
//         let mut expected_blacklist = HashSet::new();
//         expected_blacklist.insert(address);

//         assert_eq!(
//             Specification {
//                 whitelist: None,
//                 blacklist: Some(vec![address])
//             }
//             .validate()
//             .unwrap(),
//             ValidatedSpecification {
//                 whitelist: None,
//                 blacklist: Some(expected_blacklist)
//             }
//         );
//     }
// }
