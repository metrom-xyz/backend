#[macro_export]
macro_rules! impl_subgraph_scalars {
    ($($module:ident),*) => {
        $(
            cynic::impl_scalar!(metrom_commons::types::Bytes, $module::Bytes);
            cynic::impl_scalar!(metrom_commons::types::Bytes32, $module::Bytes);
            cynic::impl_scalar!(metrom_commons::types::Address, $module::Bytes);
            cynic::impl_scalar!(metrom_commons::types::BigInt, $module::BigInt);
            cynic::impl_scalar!(metrom_commons::types::BigUint, $module::BigInt);
            cynic::impl_scalar!(metrom_commons::types::BigDecimal, $module::BigDecimal);
        )*
    };
}
