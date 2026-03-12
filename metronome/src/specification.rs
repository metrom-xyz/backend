use std::collections::HashSet;

use anyhow::Context;
use metrom_commons::{
    constants::U32_1_000_000,
    types::{
        address::Address,
        specification::{Distribution, KpiGoal, PriceRange, Specification, Weighting},
    },
};

use crate::constants::{MAX_BLACKLIST_LENGTH, MAX_RANGE_TICKS_AMOUNT, MAX_WHITELIST_LENGTH};

pub trait SpecificationExt {
    fn validate(self) -> anyhow::Result<Specification>;
}

impl SpecificationExt for Specification {
    fn validate(mut self) -> anyhow::Result<Self> {
        self.whitelist = validate_address_list(self.whitelist, MAX_WHITELIST_LENGTH)
            .context("The given whitelist is not valid")?;

        self.blacklist = validate_address_list(self.blacklist, MAX_BLACKLIST_LENGTH)
            .context("The given blacklist is not valid")?;

        validate_distribution(&self.distribution)
            .context("The given specification has an invalid distribution configuration")?;

        validate_range(&self.price_range)
            .context("The given specification has an invalid price range")?;

        validate_weighting(&self.weighting)
            .context("The given specification has an invalid weighting")?;

        if self.whitelist.is_none()
            && self.blacklist.is_none()
            && self.distribution.is_none()
            && self.price_range.is_none()
            && self.weighting.is_none()
        {
            anyhow::bail!("The given specification has no fields");
        }

        Ok(self)
    }
}

fn validate_address_list(
    list: Option<Vec<Address>>,
    max_length: usize,
) -> anyhow::Result<Option<Vec<Address>>> {
    if let Some(mut list) = list {
        let len = list.len();
        if len == 0 {
            Ok(None)
        } else if len > max_length {
            anyhow::bail!("The given list has {len} elements, {max_length} is the maximum allowed");
        } else {
            let set: HashSet<Address> = list.drain(0..).collect();
            list.extend(set);
            Ok(Some(list))
        }
    } else {
        Ok(None)
    }
}

fn validate_distribution(distribution: &Option<Distribution>) -> anyhow::Result<()> {
    if let Some(distribution) = distribution {
        match distribution {
            Distribution::Kpi(kpi) => {
                if let Some(minimum_payout_percentage) = kpi.minimum_payout_percentage
                    && minimum_payout_percentage >= 1.0
                {
                    anyhow::bail!(
                        "The given minimum payout percentage ({minimum_payout_percentage}) is >= 100"
                    );
                }

                match kpi.goal {
                    KpiGoal::RangePoolTvl {
                        lower_usd_target,
                        upper_usd_target,
                    } => {
                        if upper_usd_target <= lower_usd_target {
                            anyhow::bail!(
                                "The given range is inconsistent ({upper_usd_target} <= {lower_usd_target})"
                            );
                        }
                    }
                };
            }
            Distribution::Fixed(fixed) => {
                if fixed.apr < 0.0 {
                    anyhow::bail!("The given target APR {} is < 0", fixed.apr);
                }
            }
            Distribution::Variable => {
                // no validation required: the standard campaign type
            }
        }
    }

    Ok(())
}

fn validate_range(price_range: &Option<PriceRange>) -> anyhow::Result<()> {
    if let Some(price_range) = price_range {
        let range_width = price_range.to - price_range.from;
        if range_width <= 0 {
            anyhow::bail!(
                "The given range is inconsistent ({} <= {})",
                price_range.to,
                price_range.from
            );
        } else if range_width > MAX_RANGE_TICKS_AMOUNT {
            anyhow::bail!("The given range is too wide ({range_width} > {MAX_RANGE_TICKS_AMOUNT})");
        }
    }

    Ok(())
}

fn validate_weighting(weighting: &Option<Weighting>) -> anyhow::Result<()> {
    if let Some(weighting) = weighting {
        let sum = weighting.token0 + weighting.token1 + weighting.liquidity;
        if sum != U32_1_000_000 {
            anyhow::bail!(
                "The given weighting doesn't add up to {}, but {} (token 0: {} - token 1: {}, liquidity: {})",
                U32_1_000_000,
                sum,
                weighting.token0,
                weighting.token1,
                weighting.liquidity,
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use metrom_commons::types::specification::{FixedDistribution, KpiDistribution};

    use super::*;

    #[test]
    fn test_validate() {
        // no fields
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // whitelist too long
        let whitelist_len = MAX_WHITELIST_LENGTH + 1;
        assert!(
            Specification {
                whitelist: Some(vec![Address::random(); whitelist_len]),
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // kpi with invalid minimum payout percentage
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Kpi(KpiDistribution {
                    minimum_payout_percentage: Some(1.0),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                })),
            }
            .validate()
            .is_err()
        );

        // range pool tvl kpi with invalid interval
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Kpi(KpiDistribution {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 101.0,
                        upper_usd_target: 100.0
                    }
                })),
            }
            .validate()
            .is_err()
        );

        // negative target apr in fixed variant
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Fixed(FixedDistribution { apr: -1.0 })),
            }
            .validate()
            .is_err()
        );

        // blacklist too long
        let blacklist_len = MAX_BLACKLIST_LENGTH + 1;
        assert!(
            Specification {
                whitelist: None,
                blacklist: Some(vec![Address::random(); blacklist_len]),
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // whitelist with duplicates
        let address = Address::random();
        let expected_whitelist = vec![address];

        assert_eq!(
            Specification {
                whitelist: Some(vec![address, address]),
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: Some(expected_whitelist),
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
        );

        // blacklist with duplicates
        let address = Address::random();
        let expected_blacklist = vec![address];

        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: Some(vec![address, address]),
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: Some(expected_blacklist),
                price_range: None,
                weighting: None,
                distribution: None,
            }
        );

        // inconsistent range (upper < lower)
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange { from: 10, to: 5 }),
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // inconsistent range (upper == lower)
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange { from: 10, to: 10 }),
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // too wide range
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange {
                    from: 0,
                    to: MAX_RANGE_TICKS_AMOUNT + 1
                }),
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // inconsistent weighting (sum < 1)
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: Some(Weighting {
                    token0: 2000,
                    token1: 1000,
                    liquidity: 0
                }),
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // inconsistent weighting (sum > 1)
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: Some(Weighting {
                    token0: 200_000,
                    token1: 600_000,
                    liquidity: 300_000
                }),
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // too wide range
        assert!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange {
                    from: 0,
                    to: MAX_RANGE_TICKS_AMOUNT + 1
                }),
                weighting: None,
                distribution: None,
            }
            .validate()
            .is_err()
        );

        // valid whitelist
        let address = Address::random();
        let expected_whitelist = vec![address];

        assert_eq!(
            Specification {
                whitelist: Some(vec![address]),
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: Some(expected_whitelist),
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: None,
            }
        );

        // valid blacklist
        let address = Address::random();
        let expected_blacklist = vec![address];

        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: Some(vec![address]),
                price_range: None,
                weighting: None,
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: Some(expected_blacklist),
                price_range: None,
                weighting: None,
                distribution: None,
            }
        );

        // valid kpi distribution
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Kpi(KpiDistribution {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                })),
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Kpi(KpiDistribution {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0
                    }
                })),
            }
        );

        // valid fixed distribution
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Fixed(FixedDistribution { apr: 10.0 })),
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: None,
                distribution: Some(Distribution::Fixed(FixedDistribution { apr: 10.0 })),
            }
        );

        // valid range
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange { from: 5, to: 10 }),
                weighting: None,
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: Some(PriceRange { from: 5, to: 10 }),
                weighting: None,
                distribution: None,
            }
        );

        // valid weighting
        assert_eq!(
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: Some(Weighting {
                    token0: 200_000,
                    token1: 100_000,
                    liquidity: 700_000
                }),
                distribution: None,
            }
            .validate()
            .unwrap(),
            Specification {
                whitelist: None,
                blacklist: None,
                price_range: None,
                weighting: Some(Weighting {
                    token0: 200_000,
                    token1: 100_000,
                    liquidity: 700_000
                }),
                distribution: None,
            }
        );
    }
}
