use std::{collections::HashMap, sync::Arc};

use crate::{
    resolvers::{
        addresses::AddressesResolver, amm_pools::AmmPoolsResolver, blocks::BlocksResolver,
        tokens::TokensResolver,
    },
    tx_manager::TransactionsManager,
    types::contracts::{MetromClient, Multicall3Client},
};

pub struct Resolvers {
    pub amm_pools: AmmPoolsResolver,
    pub tokens: Arc<TokensResolver>,
    pub blocks: BlocksResolver,
    pub addresses: AddressesResolver,
}

pub struct ChainContext {
    pub chain_id: i32,
    pub resolvers: Resolvers,
    pub multicall3: Arc<Multicall3Client>,
    pub metrom: Arc<MetromClient>,
    pub tx_manager: Option<Arc<TransactionsManager>>,
}

pub struct CallContext {
    pub chain_context: HashMap<i32, ChainContext>,
}
