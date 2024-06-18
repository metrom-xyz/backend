use std::fs::remove_dir_all;
use std::path::Path;

use ethers::prelude::MultiAbigen;

const GENERATED_CONTRACTS_PATH: &str = "./src/contracts";

fn main() {
    println!("cargo:rerun-if-changed=./abis");
    println!("cargo:rerun-if-changed=./src/contracts");
    println!("cargo:rerun-if-changed=../subgraph-schemas");

    if Path::new(GENERATED_CONTRACTS_PATH)
        .try_exists()
        .expect("could not check if generated contract directory exists")
    {
        remove_dir_all(GENERATED_CONTRACTS_PATH)
            .expect("could not delete generated contracts directory");
    }

    MultiAbigen::from_json_files("./abis")
        .unwrap()
        .build()
        .unwrap()
        .write_to_module(GENERATED_CONTRACTS_PATH, false)
        .unwrap();

    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../subgraph-schemas/amm.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../subgraph-schemas/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraph-schemas/metrom.graphql")
        .unwrap();
}
