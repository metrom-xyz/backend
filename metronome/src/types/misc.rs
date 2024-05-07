use chrono::NaiveDateTime;
use ethers::{
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::LocalWallet,
};
use metrom_commons::{Address, BigInt, BigUint, Bytes};

use crate::contracts::metrom::Metrom;

pub type Signer = SignerMiddleware<Provider<Http>, LocalWallet>;
pub type MetromContract = Metrom<Signer>;

#[derive(Clone)]
pub struct BlockNumberAndTime {
    pub number: BigUint,
    pub time: NaiveDateTime,
}

pub struct PositionUpdate {
    pub block: BlockNumberAndTime,
    pub id: Bytes,
    pub owner: Address,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub direct: bool,
    pub delta: BigInt,
}

pub struct TickUpdate {
    pub block: BlockNumberAndTime,
    pub new_tick: BigInt,
}

pub enum PoolUpdate {
    Position(PositionUpdate),
    Tick(TickUpdate),
}

impl PoolUpdate {
    pub fn block(&self) -> BlockNumberAndTime {
        match self {
            Self::Position(update) => update.block.clone(),
            Self::Tick(update) => update.block.clone(),
        }
    }
}
