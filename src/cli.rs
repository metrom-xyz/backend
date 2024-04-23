use std::{process::exit, sync::Arc};

use chrono::Local;
use clap::Parser;
use metrom_backend::{
    subgraph::{
        AmmSubgraphClient, AsyncAmmSubgraphOps, AsyncBlocksSubgraphOps, BlocksSubgraphClient,
    },
    types::{Address, BigUint, /* BlockNumberAndTime, */ Campaign},
    watcher::{get_weighted_lps, process_updates},
};
use num_traits::{FromPrimitive, ToPrimitive};
use serde::Serialize;

#[derive(Debug, Serialize)]
struct WeightedLpPercentage {
    pub address: Address,
    pub weight: f64,
}

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg(short, long)]
    pool: String,

    #[arg(short, long)]
    blocks_subgraph_url: String,

    #[arg(short, long)]
    amm_subgraph_url: String,

    #[arg(short, long)]
    from_block_number: String,

    #[arg(short, long)]
    to_block_number: String,
}

pub async fn run() {
    let chain_id = "1".parse::<BigUint>().unwrap();
    let amm: String = "amm".into();

    let args = Args::parse();

    let pool = Address(args.pool.parse::<ethers::types::Address>().unwrap());

    let from_block_number = args.from_block_number.parse::<BigUint>().unwrap();

    // here we add one because the updates query fetches updates from the from
    // block inclusive to the to block exclusive, but we need to also process
    // the last block sooooo...
    let to_block_number = args.to_block_number.parse::<BigUint>().unwrap()
        + BigUint(num_bigint::BigUint::from_u32(1).unwrap());
    if to_block_number <= from_block_number {
        println!("Block number {to_block_number} comes before than {from_block_number}");
        exit(1);
    }

    let blocks_subgraph_client = BlocksSubgraphClient::new(args.blocks_subgraph_url)
        .map(Arc::new)
        .unwrap();

    let amm_subgraph_client =
        AmmSubgraphClient::new(chain_id.clone(), amm.clone(), args.amm_subgraph_url)
            .map(Arc::new)
            .unwrap();

    let from_block_timestamp = blocks_subgraph_client
        .fetch_block_timestamp(&from_block_number)
        .await
        .unwrap();

    let pool_tick = amm_subgraph_client
        .fetch_pool_tick_at_block(&pool, &from_block_number)
        .await
        .unwrap();

    let mut campaign = Campaign {
        chain_id: chain_id.clone(),
        target_chain_id: chain_id,
        address: Address(
            "0x0000000000000000000000000000000000000000"
                .parse::<ethers::types::Address>()
                .unwrap(),
        ),
        from: Local::now().naive_utc(),
        to: Local::now().naive_utc(),
        pool_address: pool,
        pool_tick: Some(pool_tick),
        update_block_number: Some(from_block_number.clone()),
        update_block_timestamp: Some(from_block_timestamp),
        amm: Some(amm),
    };

    let positions = amm_subgraph_client
        .fetch_initial_campaign_positions_at_block(&campaign, &from_block_number.clone())
        .await
        .unwrap();
    println!("Fetched {} initial positions", positions.len());

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_blocks_range(
            campaign.pool_address,
            from_block_number.clone(),
            to_block_number.clone(),
        )
        .await
        .unwrap();
    println!("Fetched {} updates in range", updates.len());

    let positions = process_updates(&mut campaign, positions, updates)
        .await
        .unwrap();
    println!(
        "Processed updates: final positions amount: {}",
        positions.len()
    );

    let weighted_lps = get_weighted_lps(positions)
        .into_iter()
        .map(|lp| WeightedLpPercentage {
            address: lp.address,
            weight: lp.weight.to_f64().unwrap() / 1_000_000.0,
        })
        .collect::<Vec<WeightedLpPercentage>>();

    println!("{}", serde_json::to_string_pretty(&weighted_lps).unwrap());
}
