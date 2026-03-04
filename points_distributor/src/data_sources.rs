pub mod amms;
pub mod chateau;

use metrom_commons::types::serde::{
    SerdeAddress, SerdeAmmPoolId, SerdeB256, SerdeBytes, SerdeF64, SerdeI256, SerdeU256,
};

pub const PAGE_SIZE: usize = 1000;

#[cynic::schema("curve-amm-subgraph")]
pub mod curve_amm_subgraph_schema {}

#[cynic::schema("chateau-subgraph")]
pub mod chateau_subgraph_schema {}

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

impl_subgraph_scalars!(curve_amm_subgraph_schema);
impl_subgraph_scalars!(chateau_subgraph_schema);
