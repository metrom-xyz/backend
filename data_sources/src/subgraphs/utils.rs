pub const MIN_TICK: i32 = -887272;
pub const MAX_TICK: i32 = -MIN_TICK;

pub fn convert_i32_subgraph_fee(fee: i32, fee_unit: Option<u32>) -> Option<f64> {
    fee_unit.map(|fee_unit| (fee as f64 / fee_unit as f64) * 100.0)
}
