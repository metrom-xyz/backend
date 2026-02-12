pub mod aave_v3;
pub mod alms;
pub mod amms;
pub mod aptos_indexer_api;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod metrom;
pub mod odyssey;
pub mod utils;

use chrono::NaiveDateTime;
use metrom_commons::types::serde::{
    SerdeAddress, SerdeAmmPoolId, SerdeB256, SerdeBytes, SerdeF64, SerdeI256, SerdeU256,
    SerdeU256Native,
};

pub const PAGE_SIZE: usize = 1000;

#[cynic::schema("uniswap-v3-amm-metrom-subgraph")]
pub mod uniswap_v3_amm_metrom_subgraph_schema {}

#[cynic::schema("uniswap-v3-amm-official-subgraph")]
pub mod uniswap_v3_amm_official_subgraph_schema {}

#[cynic::schema("algebra-integral-amm-official-subgraph")]
pub mod algebra_integral_amm_official_subgraph_schema {}

#[cynic::schema("croc-amm-subgraph")]
pub mod croc_amm_subgraph_schema {}

#[cynic::schema("curve-amm-subgraph")]
pub mod curve_amm_subgraph_schema {}

#[cynic::schema("carbon-amm-subgraph")]
pub mod carbon_amm_subgraph_schema {}

#[cynic::schema("nuri-amm-subgraph")]
pub mod nuri_amm_subgraph_schema {}

#[cynic::schema("velodrome-amm-subgraph")]
pub mod velodrome_amm_subgraph_schema {}

#[cynic::schema("liquity-v2-subgraph")]
pub mod liquity_v2_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
pub mod metrom_subgraph_schema {}

#[cynic::schema("gmx-v1-subgraph")]
pub mod gmx_v1_subgraph_schema {}

#[cynic::schema("steer-alm-subgraph")]
pub mod steer_subgraph_schema {}

#[cynic::schema("swaps-subgraph")]
pub mod swaps_subgraph_schema {}

#[cynic::schema("aptos-indexer-api")]
pub mod aptos_indexer_api_schema {}

#[cynic::schema("ichi-alm-subgraph")]
pub mod ichi_subgraph_schema {}

#[cynic::schema("balancer-v3-pools-amm-subgraph")]
pub mod balancer_v3_pools_amm_subgraph_schema {}

#[cynic::schema("balancer-v3-gauges-amm-subgraph")]
pub mod balancer_v3_gauges_amm_subgraph_schema {}

#[cynic::schema("lithos-amm-subgraph")]
pub mod lithos_amm_subgraph_schema {}

#[cynic::schema("odyssey-subgraph")]
pub mod odyssey_subgraph_schema {}

#[cynic::schema("stabull-amm-subgraph")]
pub mod stabull_amm_subgraph_schema {}

#[cynic::schema("aave-v3-subgraph")]
pub mod aave_v3_subgraph_schema {}

#[macro_export]
macro_rules! impl_subgraph_scalars {
    ($($mod:ident),*) => {
        $(
            cynic::impl_scalar!(SerdeBytes, $mod::Bytes);
            cynic::impl_scalar!(SerdeB256, $mod::Bytes);
            cynic::impl_scalar!(SerdeAddress, $mod::Bytes);
            cynic::impl_scalar!(SerdeAmmPoolId, $mod::Bytes);
            cynic::impl_scalar!(SerdeU256, $mod::BigInt);
            cynic::impl_scalar!(SerdeI256, $mod::BigInt);
            cynic::impl_scalar!(SerdeF64, $mod::BigDecimal);
        )*
    };
}

impl_subgraph_scalars!(uniswap_v3_amm_metrom_subgraph_schema);
impl_subgraph_scalars!(uniswap_v3_amm_official_subgraph_schema);
impl_subgraph_scalars!(algebra_integral_amm_official_subgraph_schema);
impl_subgraph_scalars!(croc_amm_subgraph_schema);
impl_subgraph_scalars!(curve_amm_subgraph_schema);
impl_subgraph_scalars!(carbon_amm_subgraph_schema);
impl_subgraph_scalars!(nuri_amm_subgraph_schema);
impl_subgraph_scalars!(velodrome_amm_subgraph_schema);
impl_subgraph_scalars!(liquity_v2_subgraph_schema);
impl_subgraph_scalars!(metrom_subgraph_schema);
impl_subgraph_scalars!(gmx_v1_subgraph_schema);
impl_subgraph_scalars!(steer_subgraph_schema);
impl_subgraph_scalars!(swaps_subgraph_schema);
impl_subgraph_scalars!(ichi_subgraph_schema);
impl_subgraph_scalars!(balancer_v3_pools_amm_subgraph_schema);
impl_subgraph_scalars!(balancer_v3_gauges_amm_subgraph_schema);
impl_subgraph_scalars!(lithos_amm_subgraph_schema);
impl_subgraph_scalars!(odyssey_subgraph_schema);
impl_subgraph_scalars!(stabull_amm_subgraph_schema);
impl_subgraph_scalars!(aave_v3_subgraph_schema);

cynic::impl_scalar!(u64, aptos_indexer_api_schema::numeric);
cynic::impl_scalar!(SerdeU256Native, aptos_indexer_api_schema::numeric);
cynic::impl_scalar!(NaiveDateTime, aptos_indexer_api_schema::timestamp);
