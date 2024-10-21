// TODO: instead of having one subgraph for each different AMM type
// we could have 2, one for concentrated liquidity, and one for
// full range liquidity, massively reducing code repetition

pub mod concentrated_liquidity_v3;
pub mod stable_swap_2;
pub mod stable_swap_3;
