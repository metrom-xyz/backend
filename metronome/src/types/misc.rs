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

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: BigUint,
    pub timestamp: NaiveDateTime,
}

pub struct PositionUpdate {
    pub id: Bytes,
    pub owner: Address,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub direct: bool,
    pub delta: BigInt,
}

pub struct TickUpdate {
    pub new_tick: BigInt,
}

pub enum PoolUpdatePayload {
    Position(PositionUpdate),
    Tick(TickUpdate),
}

pub struct PoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: PoolUpdatePayload,
}
