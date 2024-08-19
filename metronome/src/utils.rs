use chrono::NaiveDateTime;
use metrom_commons::types::BigDecimal;

#[derive(Clone, Debug)]
pub struct Measurement {
    pub timestamp: NaiveDateTime,
    pub value: BigDecimal,
}

pub struct Measurements(Vec<Measurement>);

impl Measurements {
    pub fn new(mut measurements: Vec<Measurement>) -> Self {
        measurements.sort_by_key(|measurement| measurement.timestamp);
        Self(measurements)
    }

    pub fn latest_in_range(&self, from: NaiveDateTime, to: NaiveDateTime) -> Option<BigDecimal> {
        for measurement in self.0.iter().rev() {
            if measurement.timestamp <= to {
                return if measurement.timestamp >= from {
                    Some(measurement.value.clone())
                } else {
                    None
                };
            }
        }
        None
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use chrono::Utc;
    use metrom_commons::types::BD_0;

    use super::*;

    #[test]
    pub fn test_latest_in_range() {
        let now = Utc::now().naive_utc();

        // no measurement
        assert_eq!(
            Measurements::new(vec![]).latest_in_range(now - Duration::from_secs(5), now,),
            None
        );

        // single measurement after "to"
        assert_eq!(
            Measurements::new(vec![Measurement {
                timestamp: Utc::now().naive_utc(),
                value: BD_0.clone()
            }])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            None
        );

        // single measurement before "from"
        assert_eq!(
            Measurements::new(vec![Measurement {
                timestamp: Utc::now().naive_utc() - Duration::from_secs(15),
                value: BD_0.clone()
            }])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            None
        );

        // single measurement inside range
        let value = "10.234".parse::<BigDecimal>().unwrap();
        assert_eq!(
            Measurements::new(vec![Measurement {
                timestamp: Utc::now().naive_utc() - Duration::from_secs(8),
                value: value.clone()
            }])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            Some(value)
        );

        // multiple measurements inside range (only the latest is picked)
        let value = "1662.234".parse::<BigDecimal>().unwrap();
        assert_eq!(
            Measurements::new(vec![
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(9),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(8),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(6),
                    value: value.clone()
                }
            ])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            Some(value)
        );

        // multiple unordered measurements inside range (only the latest is picked)
        let value = "1662.234".parse::<BigDecimal>().unwrap();
        assert_eq!(
            Measurements::new(vec![
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(6),
                    value: value.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(8),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(9),
                    value: BD_0.clone()
                },
            ])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            Some(value)
        );

        // multiple unordered measurements inside and outsid range on both sides
        // (only the latest is picked)
        let value = "1762.88".parse::<BigDecimal>().unwrap();
        assert_eq!(
            Measurements::new(vec![
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(10),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(30),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(6),
                    value: value.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(9),
                    value: BD_0.clone()
                },
                Measurement {
                    timestamp: Utc::now().naive_utc() - Duration::from_secs(2),
                    value: BD_0.clone()
                },
            ])
            .latest_in_range(now - Duration::from_secs(10), now - Duration::from_secs(5)),
            Some(value)
        );
    }
}
