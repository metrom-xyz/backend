use std::{collections::HashMap, sync::Arc};

use anchor_client::Program;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_keypair::Keypair;

use crate::{
    resolvers::{addresses::AddressesResolver, blocks::BlocksResolver, tokens::TokensResolver},
    tx_manager::TransactionsManager,
};

pub struct Resolvers {
    pub tokens: TokensResolver,
    pub blocks: BlocksResolver,
    pub addresses: AddressesResolver,
}

pub struct ChainContext {
    pub chain_id: i32,
    pub resolvers: Resolvers,
    pub metrom: Arc<Program<Arc<Keypair>>>,
    pub rpc_client: Arc<RpcClient>,
    pub tx_manager: Arc<TransactionsManager>,
}

pub struct CallContext {
    pub chain_context: HashMap<i32, ChainContext>,
}
