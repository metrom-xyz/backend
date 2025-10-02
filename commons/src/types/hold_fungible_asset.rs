use crate::types::address::Address;

#[derive(Clone, Debug)]
pub struct HoldFungibleAssetTarget {
    pub asset_address: Address,
    pub staking_asset_addresses: Vec<Address>,
}
