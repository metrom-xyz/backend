use cynic::{InlineFragments, QueryFragment, QueryVariables, impl_scalar};
use metrom_commons::types::{address::Address, serde::SerdeU256};
use serde::{Deserialize, Serialize};

#[cynic::schema("sui")]
pub mod schema {}

impl_scalar!(u64, schema::UInt53);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SuiAddress(pub String);
impl_scalar!(SuiAddress, schema::SuiAddress);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct I32 {
    pub bits: u32,
}

impl I32 {
    pub fn tick(&self) -> i32 {
        self.bits as i32
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PoolContents {
    pub current_sqrt_price: SerdeU256,
    pub current_tick_index: I32,
    pub fee_rate: SerdeU256,
    pub tick_spacing: u32,
    pub position_manager: PositionManager,
}

impl_scalar!(PoolContents, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PositionManager {
    pub positions: PositionTable,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PositionTable {
    pub id: Address,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PositionNode {
    pub value: PositionInfo,
}

impl_scalar!(PositionNode, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PositionInfo {
    pub position_id: Address,
    pub liquidity: SerdeU256,
    pub tick_lower_index: I32,
    pub tick_upper_index: I32,
}

#[derive(QueryVariables, Debug)]
pub struct PoolVariables {
    pub pool: SuiAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "PoolVariables")]
pub struct PoolQuery {
    pub checkpoint: Option<Checkpoint>,
    #[arguments(address: $pool)]
    pub object: Option<Object>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct Checkpoint {
    pub sequence_number: u64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct Object {
    pub as_move_object: Option<PoolMoveObject>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveObject")]
pub struct PoolMoveObject {
    pub contents: Option<PoolMoveValue>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct PoolMoveValue {
    #[cynic(rename = "type")]
    pub type_: Option<MoveType>,
    pub json: Option<PoolContents>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct MoveType {
    pub repr: String,
}

#[derive(QueryVariables, Debug)]
pub struct PositionsVariables {
    pub table: Option<SuiAddress>,
    pub checkpoint: Option<u64>,
    pub cursor: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "Query",
    variables = "PositionsVariables"
)]
pub struct PositionsQuery {
    #[arguments(address: $table, atCheckpoint: $checkpoint)]
    pub address: Option<PositionTableAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "Address",
    variables = "PositionsVariables"
)]
pub struct PositionTableAddress {
    #[arguments(first: 50, after: $cursor)]
    pub dynamic_fields: Option<DynamicFieldConnection>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct DynamicFieldConnection {
    pub nodes: Vec<DynamicField>,
    pub page_info: PageInfo,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct DynamicField {
    pub value: Option<DynamicFieldValue>,
}

#[derive(InlineFragments, Debug)]
#[cynic(schema = "sui", graphql_type = "DynamicFieldValue")]
pub enum DynamicFieldValue {
    MoveValue(PositionMoveValue),
    #[cynic(fallback)]
    Unknown,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct PositionMoveValue {
    pub json: Option<PositionNode>,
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
pub struct OwnersVariables {
    pub keys: Vec<ObjectKey>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "OwnersVariables")]
pub struct OwnersQuery {
    #[arguments(keys: $keys)]
    pub multi_get_objects: Vec<Option<OwnerObject>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Object")]
pub struct OwnerObject {
    pub address: SuiAddress,
    pub owner: Option<Owner>,
}

#[derive(InlineFragments, Debug)]
#[cynic(schema = "sui", graphql_type = "Owner")]
pub enum Owner {
    AddressOwner(AddressOwner),
    ConsensusAddressOwner(ConsensusAddressOwner),
    ObjectOwner(ObjectOwner),
    #[cynic(fallback)]
    Unknown,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct AddressOwner {
    pub address: Option<OwnerAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct ConsensusAddressOwner {
    pub address: Option<OwnerAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct ObjectOwner {
    pub address: Option<OwnerAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Address")]
pub struct OwnerAddress {
    pub address: SuiAddress,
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

#[derive(cynic::InputObject, Clone, Debug)]
#[cynic(schema = "sui", graphql_type = "ObjectFilter")]
pub struct ObjectFilter {
    pub owner: Option<SuiAddress>,
    pub owner_kind: Option<OwnerKind>,
    #[cynic(rename = "type")]
    pub type_: Option<String>,
}

#[derive(QueryVariables, Debug)]
pub struct FarmPoolsVariables {
    pub filter: ObjectFilter,
    pub cursor: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "Query",
    variables = "FarmPoolsVariables"
)]
pub struct FarmPoolsQuery {
    #[arguments(first: 50, after: $cursor, filter: $filter)]
    pub objects: Option<FarmObjectConnection>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "ObjectConnection")]
pub struct FarmObjectConnection {
    pub nodes: Vec<FarmPoolObject>,
    pub page_info: PageInfo,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Object")]
pub struct FarmPoolObject {
    pub as_move_object: Option<FarmPoolMoveObject>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveObject")]
pub struct FarmPoolMoveObject {
    pub contents: Option<FarmPoolMoveValue>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct FarmPoolMoveValue {
    pub json: Option<FarmPoolContents>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FarmPoolContents {
    pub clmm_pool_id: Address,
    pub positions: FarmPositionTable,
}
impl_scalar!(FarmPoolContents, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FarmPositionTable {
    pub id: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "Address",
    variables = "PositionsVariables"
)]
pub struct FarmPositionTableAddress {
    #[arguments(first: 50, after: $cursor)]
    pub dynamic_fields: Option<FarmDynamicFieldConnection>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "DynamicFieldConnection")]
pub struct FarmDynamicFieldConnection {
    pub nodes: Vec<FarmDynamicField>,
    pub page_info: PageInfo,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "DynamicField")]
pub struct FarmDynamicField {
    pub value: Option<FarmDynamicFieldValue>,
}

#[derive(InlineFragments, Debug)]
#[cynic(schema = "sui", graphql_type = "DynamicFieldValue")]
pub enum FarmDynamicFieldValue {
    MoveValue(FarmPositionMoveValue),
    #[cynic(fallback)]
    Unknown,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct FarmPositionMoveValue {
    pub json: Option<FarmWrappedNode>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FarmWrappedNode {
    pub value: FarmWrappedInfo,
}
impl_scalar!(FarmWrappedNode, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FarmWrappedInfo {
    pub id: Address,
    pub clmm_position_id: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "sui",
    graphql_type = "Query",
    variables = "PositionsVariables"
)]
pub struct FarmPositionsQuery {
    #[arguments(address: $table, atCheckpoint: $checkpoint)]
    pub address: Option<FarmPositionTableAddress>,
}
