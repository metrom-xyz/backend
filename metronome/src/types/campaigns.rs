mod measurable;
mod processable;
mod snapshottable;

pub use measurable::{MeasurableCampaign, MeasurableTarget};

pub use processable::{
    Distributions, KpiMeasurement, PointAssignment,
    ProcessableAmmPool, ProcessableCampaign, ProcessableDistributables, ProcessableTarget,
    ProcessableTargetedCampaign, Reward,
};

pub use snapshottable::SnapshottableCampaign;
