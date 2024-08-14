use chrono::NaiveDateTime;
use metrom_commons::types::BigDecimal;
use thiserror::Error;

#[derive(Clone)]
pub struct Measurement {
    pub timestamp: NaiveDateTime,
    pub value: BigDecimal,
}

#[derive(Error, Debug)]
pub enum ClosestToWithLimitError {
    #[error("No valid measurement closest to timestamp with limit")]
    NoItem,
}

pub struct Measurements(Vec<Measurement>);

impl Measurements {
    pub fn new(mut measurements: Vec<Measurement>) -> Self {
        measurements.sort_by_key(|measurement| measurement.timestamp);
        Self(measurements)
    }

    pub fn latest_in_range(&self, from: NaiveDateTime, to: NaiveDateTime) -> Option<BigDecimal> {
        let mut latest = None;
        for measurements in self.0.windows(2) {
            if measurements[0].timestamp <= to && measurements[1].timestamp > to {
                latest = Some(measurements[0].clone());
                break;
            }
        }

        latest
            .filter(|measurement| measurement.timestamp >= from)
            .map(|measurement| measurement.value)
    }
}
