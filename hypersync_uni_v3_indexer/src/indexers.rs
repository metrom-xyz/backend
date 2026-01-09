pub mod factory;
pub mod pools_and_nft_position_manager;

pub struct IndexerBundle<D> {
    pub next_block: u64,
    pub data: D,
}
