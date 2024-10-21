fn main() {
    println!("cargo:rerun-if-changed=../subgraphs");

    cynic_codegen::register_schema("concentrated-liquidity-v3-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/concentrated-liquidity-v3.graphql")
        .unwrap();
    
    cynic_codegen::register_schema("stable-swap-2-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/stable-swap-2.graphql")
        .unwrap();
    
    cynic_codegen::register_schema("stable-swap-3-amm-subgraph")
        .from_sdl_file("../subgraphs/amms/stable-swap-3.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../subgraphs/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraphs/metrom.graphql")
        .unwrap();
}
