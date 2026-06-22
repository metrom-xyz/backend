use cynic::{QueryFragment, QueryVariables, impl_scalar};
use metrom_commons::types::serde::SerdeU256;
use serde::{Deserialize, Serialize};

#[cynic::schema("sui")]
pub mod schema {}

impl_scalar!(u64, schema::UInt53);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SuiAddress(pub String);
impl_scalar!(SuiAddress, schema::SuiAddress);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Balance {
    pub value: SerdeU256,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PoolContents {
    pub coin_a: Balance,
    pub coin_b: Balance,
    pub liquidity: SerdeU256,
    pub current_sqrt_price: SerdeU256,
    pub fee_rate: SerdeU256,
}
impl_scalar!(PoolContents, schema::JSON);

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct MoveType {
    pub repr: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct PoolMoveValue {
    #[cynic(rename = "type")]
    pub type_: Option<MoveType>,
    pub json: Option<PoolContents>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveObject")]
pub struct PoolMoveObject {
    pub contents: Option<PoolMoveValue>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Object")]
pub struct PoolObject {
    pub address: SuiAddress,
    pub as_move_object: Option<PoolMoveObject>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct PageInfo {
    pub has_next_page: bool,
    pub end_cursor: Option<String>,
}

#[derive(cynic::InputObject, Debug, Clone)]
#[cynic(schema = "sui", graphql_type = "ObjectKey")]
pub struct ObjectKey {
    pub address: SuiAddress,
    pub at_checkpoint: Option<u64>,
    pub root_version: Option<u64>,
    pub version: Option<u64>,
}

#[derive(QueryVariables, Debug)]
pub struct PoolsByIdsVariables {
    pub keys: Vec<ObjectKey>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "PoolsByIdsVariables")]
pub struct PoolsByIdsQuery {
    #[arguments(keys: $keys)]
    pub multi_get_objects: Vec<Option<PoolObject>>,
}

#[derive(cynic::Enum, Clone, Copy, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "OwnerKind",
    rename_all = "SCREAMING_SNAKE_CASE"
)]
pub enum OwnerKind {
    Address,
    Object,
    Shared,
    Immutable,
}

#[derive(cynic::InputObject, Debug, Clone)]
#[cynic(schema = "sui", graphql_type = "ObjectFilter")]
pub struct ObjectFilter {
    pub owner: Option<SuiAddress>,
    pub owner_kind: Option<OwnerKind>,
    #[cynic(rename = "type")]
    pub type_: Option<String>,
}

#[derive(QueryVariables, Debug)]
pub struct PoolsByTypeVariables {
    pub filter: ObjectFilter,
    pub cursor: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "PoolsByTypeVariables")]
pub struct PoolsByTypeQuery {
    #[arguments(first: 50, after: $cursor, filter: $filter)]
    pub objects: Option<PoolObjectConnection>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "ObjectConnection")]
pub struct PoolObjectConnection {
    pub nodes: Vec<PoolObject>,
    pub page_info: PageInfo,
}

