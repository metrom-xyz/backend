use metrom_sui_indexer_sdk::utils::ObjectId;
use serde::Deserialize;

pub const POOL_MODULE: &str = "pool";

pub const OPEN_POSITION_EVENT: &str = "OpenPositionEvent";
pub const ADD_LIQUIDITY_EVENT: &str = "AddLiquidityEvent";
pub const REMOVE_LIQUIDITY_EVENT: &str = "RemoveLiquidityEvent";
pub const ADD_LIQUIDITY_V2_EVENT: &str = "AddLiquidityV2Event";
pub const REMOVE_LIQUIDITY_V2_EVENT: &str = "RemoveLiquidityV2Event";
pub const SWAP_EVENT: &str = "SwapEvent";

pub const ADD_LIQUIDITY_PREFIX: &str = "AddLiquidity";
pub const REMOVE_LIQUIDITY_PREFIX: &str = "RemoveLiquidity";

#[derive(Deserialize, Clone, Copy)]
pub struct I32 {
    pub bits: u32,
}

impl I32 {
    pub fn value(&self) -> i32 {
        self.bits as i32
    }
}

#[derive(Deserialize)]
pub struct OpenPositionEvent {
    pub pool: ObjectId,
    pub tick_lower: I32,
    pub tick_upper: I32,
    pub position: ObjectId,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct ClosePositionEvent {
    pub pool: ObjectId,
    pub position: ObjectId,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct LiquidityEvent {
    pub pool: ObjectId,
    pub position: ObjectId,
    pub tick_lower: I32,
    pub tick_upper: I32,
    pub liquidity: u128,
    pub after_liquidity: u128,
    pub amount_a: u64,
    pub amount_b: u64,
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct LiquidityEventV2 {
    pub pool: ObjectId,
    pub position: ObjectId,
    pub tick_lower: I32,
    pub tick_upper: I32,
    pub liquidity: u128,
    pub after_liquidity: u128,
    pub current_sqrt_price: u128,
    pub amount_a: u64,
    pub amount_b: u64,
}

impl From<LiquidityEventV2> for LiquidityEvent {
    fn from(event: LiquidityEventV2) -> Self {
        Self {
            pool: event.pool,
            position: event.position,
            tick_lower: event.tick_lower,
            tick_upper: event.tick_upper,
            liquidity: event.liquidity,
            after_liquidity: event.after_liquidity,
            amount_a: event.amount_a,
            amount_b: event.amount_b,
        }
    }
}

#[allow(dead_code)]
#[derive(Deserialize)]
pub struct SwapEvent {
    pub atob: bool,
    pub pool: ObjectId,
    pub partner: ObjectId,
    pub amount_in: u64,
    pub amount_out: u64,
    pub ref_amount: u64,
    pub fee_amount: u64,
    pub vault_a_amount: u64,
    pub vault_b_amount: u64,
    pub before_sqrt_price: u128,
    pub after_sqrt_price: u128,
    pub steps: u64,
}
