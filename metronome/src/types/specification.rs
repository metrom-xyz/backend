use std::collections::HashSet;

use metrom_commons::types::{
    raw_specification::{KpiGoal, KpiSpecification, RawSpecification},
    Address, BigUint, Bytes32, Specification,
};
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
    #[error("The given specification has no fields")]
    Empty,
}

pub fn validate_raw_campaign_specification(
    chain_id: BigUint,
    campaign_id: Bytes32,
    mut specification: RawSpecification,
) -> Result<Specification, ValidateRawCampaignSpecificationError> {
    specification.whitelist = validate_address_list(specification.whitelist, MAX_WHITELIST_LENGTH)
        .map_err(ValidateRawCampaignSpecificationError::Whitelist)?;

    specification.blacklist = validate_address_list(specification.blacklist, MAX_BLACKLIST_LENGTH)
        .map_err(ValidateRawCampaignSpecificationError::Blacklist)?;

    validate_kpi(&specification.kpi).map_err(ValidateRawCampaignSpecificationError::Kpi)?;

    if specification.whitelist.is_none()
        && specification.blacklist.is_none()
        && specification.kpi.is_none()
    {
        Err(ValidateRawCampaignSpecificationError::Empty)?;
    }

    Ok(Specification {
        chain_id,
        campaign_id,
        body: specification,
    })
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
    MinimumPayoutPercentage(f32),
    #[error("The given range is inconsistent ({0} <= {1})")]
    InconsistentRange(f64, f64),
}

fn validate_kpi(kpi: &Option<KpiSpecification>) -> Result<(), ValidateKpiError> {
    if let Some(kpi) = kpi {
        if let Some(minimum_payout_percentage) = kpi.minimum_payout_percentage {
            if minimum_payout_percentage >= 100.0 {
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
                    Err(ValidateKpiError::InconsistentRange(
                        lower_usd_target,
                        upper_usd_target,
                    ))?
                }
            }
        };
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_validate() {
        // no fields
        assert!(validate_raw_campaign_specification(
            "1".parse::<BigUint>().unwrap(),
            Bytes32::zero(),
            RawSpecification {
                whitelist: None,
                blacklist: None,
                kpi: None
            }
        )
        .is_err_and(|err| matches!(err, ValidateRawCampaignSpecificationError::Empty)));

        // whitelist too long
        let whitelist_len = MAX_WHITELIST_LENGTH + 1;
        assert!(validate_raw_campaign_specification(
            "1".parse::<BigUint>().unwrap(),
            Bytes32::zero(),
            RawSpecification {
                whitelist: Some(vec![Address::random(); whitelist_len]),
                blacklist: None,
                kpi: None
            }
        )
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Whitelist(err) = err {
                let ValidateAddressListError::TooLong(size, limit) = err;
                return size == whitelist_len && limit == MAX_WHITELIST_LENGTH;
            }
            false
        }));

        // kpi with invalid minimum payout percentage
        assert!(validate_raw_campaign_specification(
            "1".parse::<BigUint>().unwrap(),
            Bytes32::random(),
            RawSpecification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(100.0),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                })
            }
        )
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Kpi(err) = err {
                if let ValidateKpiError::MinimumPayoutPercentage(value) = err {
                    return value == 100.0;
                }
            }
            false
        }));

        // range pool tvl kpi with invalid interval
        assert!(validate_raw_campaign_specification(
            "1".parse::<BigUint>().unwrap(),
            Bytes32::random(),
            RawSpecification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 101.0,
                        upper_usd_target: 100.0
                    }
                })
            }
        )
        .is_err_and(|err| {
            if let ValidateRawCampaignSpecificationError::Kpi(err) = err {
                if let ValidateKpiError::InconsistentRange(lower, upper) = err {
                    return lower == 101.0 && upper == 100.0;
                }
            }
            false
        }));

        // blacklist too long
        let blacklist_len = MAX_BLACKLIST_LENGTH + 1;
        assert!(validate_raw_campaign_specification(
            "1".parse::<BigUint>().unwrap(),
            Bytes32::zero(),
            RawSpecification {
                whitelist: None,
                blacklist: Some(vec![Address::random(); blacklist_len]),
                kpi: None
            }
        )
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

        let chain_id = "1".parse::<BigUint>().unwrap();
        let campaign_id = Bytes32::random();
        assert_eq!(
            validate_raw_campaign_specification(
                chain_id.clone(),
                campaign_id,
                RawSpecification {
                    whitelist: Some(vec![address, address]),
                    blacklist: None,
                    kpi: None
                }
            )
            .unwrap(),
            Specification {
                chain_id,
                campaign_id,
                body: RawSpecification {
                    whitelist: Some(expected_whitelist),
                    blacklist: None,
                    kpi: None
                }
            }
        );

        // blacklist with duplicates
        let address = Address::random();
        let expected_blacklist = vec![address];

        let chain_id = "1".parse::<BigUint>().unwrap();
        let campaign_id = Bytes32::random();
        assert_eq!(
            validate_raw_campaign_specification(
                chain_id.clone(),
                campaign_id,
                RawSpecification {
                    whitelist: None,
                    blacklist: Some(vec![address, address]),
                    kpi: None
                }
            )
            .unwrap(),
            Specification {
                chain_id,
                campaign_id,
                body: RawSpecification {
                    whitelist: None,
                    blacklist: Some(expected_blacklist),
                    kpi: None
                }
            }
        );

        // valid whitelist
        let address = Address::random();
        let expected_whitelist = vec![address];

        let chain_id = "1".parse::<BigUint>().unwrap();
        let campaign_id = Bytes32::random();
        assert_eq!(
            validate_raw_campaign_specification(
                chain_id.clone(),
                campaign_id,
                RawSpecification {
                    whitelist: Some(vec![address]),
                    blacklist: None,
                    kpi: None
                }
            )
            .unwrap(),
            Specification {
                chain_id,
                campaign_id,
                body: RawSpecification {
                    whitelist: Some(expected_whitelist),
                    blacklist: None,
                    kpi: None
                }
            }
        );

        // valid blacklist
        let address = Address::random();
        let expected_blacklist = vec![address];

        let chain_id = "1".parse::<BigUint>().unwrap();
        let campaign_id = Bytes32::random();
        assert_eq!(
            validate_raw_campaign_specification(
                chain_id.clone(),
                campaign_id,
                RawSpecification {
                    whitelist: None,
                    blacklist: Some(vec![address]),
                    kpi: None
                }
            )
            .unwrap(),
            Specification {
                chain_id,
                campaign_id,
                body: RawSpecification {
                    whitelist: None,
                    blacklist: Some(expected_blacklist),
                    kpi: None
                }
            }
        );

        // valid kpi
        let chain_id = "1".parse::<BigUint>().unwrap();
        let campaign_id = Bytes32::random();
        assert_eq!(
            validate_raw_campaign_specification(
                chain_id.clone(),
                campaign_id,
                RawSpecification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: Some(50.0),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0
                        }
                    })
                }
            )
            .unwrap(),
            Specification {
                chain_id,
                campaign_id,
                body: RawSpecification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: Some(50.0),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0
                        }
                    })
                }
            }
        );
    }
}
