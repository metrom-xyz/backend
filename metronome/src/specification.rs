use std::collections::HashSet;

use alloy::primitives::{Address, BigIntConversionError};
use metrom_commons::types::specification::{KpiGoal, KpiSpecification, PriceRange, Specification};
use thiserror::Error;

const MAX_WHITELIST_LENGTH: usize = 20;
const MAX_BLACKLIST_LENGTH: usize = 20;

#[derive(Error, Debug)]
pub enum ValidateRawCampaignSpecificationError {
    #[error("The given whitelist is not valid")]
    Whitelist(#[source] ValidateAddressListError),
    #[error("The given blacklist is not valid")]
    Blacklist(#[source] ValidateAddressListError),
    #[error("The given specification has an invalid KPI")]
    Kpi(#[source] ValidateKpiError),
    #[error("The given specification has an invalid price range")]
    PriceRange(#[source] ValidatePriceRangeError),
    #[error("The given specification has no fields")]
    Empty,
}

pub trait SpecificationExt {
    fn validate(self) -> Result<Specification, ValidateRawCampaignSpecificationError>;
}

impl SpecificationExt for Specification {
    fn validate(mut self) -> Result<Self, ValidateRawCampaignSpecificationError> {
        self.whitelist = validate_address_list(self.whitelist, MAX_WHITELIST_LENGTH)
            .map_err(ValidateRawCampaignSpecificationError::Whitelist)?;

        self.blacklist = validate_address_list(self.blacklist, MAX_BLACKLIST_LENGTH)
            .map_err(ValidateRawCampaignSpecificationError::Blacklist)?;

        validate_kpi(&self.kpi).map_err(ValidateRawCampaignSpecificationError::Kpi)?;

        validate_range(&self.price_range)
            .map_err(ValidateRawCampaignSpecificationError::PriceRange)?;

        if self.whitelist.is_none()
            && self.blacklist.is_none()
            && self.kpi.is_none()
            && self.price_range.is_none()
        {
            Err(ValidateRawCampaignSpecificationError::Empty)?;
        }

        Ok(self)
    }
}

#[derive(Error, Debug)]
pub enum ValidateAddressListError {
    #[error("The given list has {0} elements, {1} is the maximum allowed")]
    TooLong(usize, usize),
}

fn validate_address_list(
    list: Option<Vec<Address>>,
    max_length: usize,
) -> Result<Option<Vec<Address>>, ValidateAddressListError> {
    if let Some(mut list) = list {
        let len = list.len();
        if len == 0 {
            Ok(None)
        } else if len > max_length {
            Err(ValidateAddressListError::TooLong(len, max_length))
        } else {
            let set: HashSet<Address> = list.drain(0..).collect();
            list.extend(set);
            Ok(Some(list))
        }
    } else {
        Ok(None)
    }
}

#[derive(Error, Debug)]
pub enum ValidateKpiError {
    #[error("The given minimum payout percentage is >= 100 ({0})")]
    MinimumPayoutPercentage(f64),
    #[error("The given range is inconsistent ({0} <= {1})")]
    Range(f64, f64),
}

fn validate_kpi(kpi: &Option<KpiSpecification>) -> Result<(), ValidateKpiError> {
    if let Some(kpi) = kpi {
        if let Some(minimum_payout_percentage) = kpi.minimum_payout_percentage {
            if minimum_payout_percentage >= 1.0 {
                Err(ValidateKpiError::MinimumPayoutPercentage(
                    minimum_payout_percentage,
                ))?;
            }
        }

        match kpi.goal {
            KpiGoal::RangePoolTvl {
                lower_usd_target,
                upper_usd_target,
            } => {
                if upper_usd_target <= lower_usd_target {
                    Err(ValidateKpiError::Range(upper_usd_target, lower_usd_target))?
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ValidatePriceRangeError {
    #[error("{0} is negative")]
    NegativeFrom(f64),
    #[error("{0} is negative")]
    NegativeTo(f64),
    #[error("The given range is inconsistent ({0} <= {1})")]
    Inconsistent(f64, f64),
    #[error("{0} translates to an invalid tick")]
    InvalidFromTick(f64, #[source] BigIntConversionError),
    #[error("{0} translates to an invalid tick")]
    InvalidToTick(f64, #[source] BigIntConversionError),
}

fn validate_range(price_range: &Option<PriceRange>) -> Result<(), ValidatePriceRangeError> {
    if let Some(price_range) = price_range {
        if price_range.from < 0.0 {
            Err(ValidatePriceRangeError::NegativeFrom(price_range.from))?
        }

        if price_range.to < 0.0 {
            Err(ValidatePriceRangeError::NegativeTo(price_range.to))?
        }

        if price_range.to <= price_range.from {
            Err(ValidatePriceRangeError::Inconsistent(
                price_range.to,
                price_range.from,
            ))?
        }
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_validate() {
        // no fields
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: None,
            price_range: None,
        }
        .validate()
        .is_err_and(|err| matches!(err, ValidateRawCampaignSpecificationError::Empty)));

        // whitelist too long
        let whitelist_len = MAX_WHITELIST_LENGTH + 1;
        assert!(Specification {
            whitelist: Some(vec![Address::random(); whitelist_len]),
            blacklist: None,
            kpi: None,
            price_range: None,
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Whitelist(err) = err {
                let ValidateAddressListError::TooLong(size, limit) = err;
                return size == whitelist_len && limit == MAX_WHITELIST_LENGTH;
            }
            false
        }));

        // kpi with invalid minimum payout percentage
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: Some(1.0),
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0
                }
            }),
            price_range: None,
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Kpi(
                ValidateKpiError::MinimumPayoutPercentage(value),
            ) = err
            {
                return value == 1.0;
            }
            false
        }));

        // range pool tvl kpi with invalid interval
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 101.0,
                    upper_usd_target: 100.0
                }
            }),
            price_range: None,
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Kpi(ValidateKpiError::Range(
                upper,
                lower,
            )) = err
            {
                return lower == 101.0 && upper == 100.0;
            }
            false
        }));

        // blacklist too long
        let blacklist_len = MAX_BLACKLIST_LENGTH + 1;
        assert!(Specification {
            whitelist: None,
            blacklist: Some(vec![Address::random(); blacklist_len]),
            kpi: None,
            price_range: None,
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Blacklist(err) = err {
                let ValidateAddressListError::TooLong(size, limit) = err;
                return size == blacklist_len && limit == MAX_BLACKLIST_LENGTH;
            }
            false
        }));

        // whitelist with duplicates
        let address = Address::random();
        let expected_whitelist = vec![address];

        assert_eq!(
            Specification {
                whitelist: Some(vec![address, address]),
                blacklist: None,
                kpi: None,
                price_range: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: Some(expected_whitelist),
                blacklist: None,
                kpi: None,
                price_range: None,
            }
        );

        // blacklist with duplicates
        let address = Address::random();
        let expected_blacklist = vec![address];

        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: Some(vec![address, address]),
                kpi: None,
                price_range: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: Some(expected_blacklist),
                kpi: None,
                price_range: None,
            }
        );

        // negative from
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: None,
            price_range: Some(PriceRange {
                from: -10.0,
                to: 5.0
            }),
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::PriceRange(err) = err {
                if let ValidatePriceRangeError::NegativeFrom(from) = err {
                    return from == -10.0;
                }
                return false;
            }
            false
        }));

        // negative to
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: None,
            price_range: Some(PriceRange {
                from: 10.0,
                to: -5.0
            }),
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::PriceRange(err) = err {
                if let ValidatePriceRangeError::NegativeTo(to) = err {
                    return to == -5.0;
                }
                return false;
            }
            false
        }));

        // inconsistent range (upper < lower)
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: None,
            price_range: Some(PriceRange {
                from: 10.0,
                to: 5.0
            }),
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::PriceRange(err) = err {
                if let ValidatePriceRangeError::Inconsistent(to, from) = err {
                    return to == 5.0 && from == 10.0;
                }
                return false;
            }
            false
        }));

        // inconsistent range (upper == lower)
        assert!(Specification {
            whitelist: None,
            blacklist: None,
            kpi: None,
            price_range: Some(PriceRange {
                from: 10.0,
                to: 10.0
            }),
        }
        .validate()
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::PriceRange(err) = err {
                if let ValidatePriceRangeError::Inconsistent(from, to) = err {
                    return to == 10.0 && from == 10.0;
                }
                return false;
            }
            false
        }));

        // valid whitelist
        let address = Address::random();
        let expected_whitelist = vec![address];

        assert_eq!(
            Specification {
                whitelist: Some(vec![address]),
                blacklist: None,
                kpi: None,
                price_range: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: Some(expected_whitelist),
                blacklist: None,
                kpi: None,
                price_range: None,
            }
        );

        // valid blacklist
        let address = Address::random();
        let expected_blacklist = vec![address];

        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: Some(vec![address]),
                kpi: None,
                price_range: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: Some(expected_blacklist),
                kpi: None,
                price_range: None,
            }
        );

        // valid kpi
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                }),
                price_range: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                }),
                price_range: None,
            }
        );

        // valid range
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                kpi: None,
                price_range: Some(PriceRange {
                    from: 5.0,
                    to: 10.0
                }),
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                kpi: None,
                price_range: Some(PriceRange {
                    from: 5.0,
                    to: 10.0
                }),
            }
        );
    }
}
