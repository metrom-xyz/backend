fn main() {
    cynic_codegen::register_schema("pools-amm-subgraph")
        .from_sdl_file("../../subgraphs/amms/pools.graphql")
        .unwrap();
}
