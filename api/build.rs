fn main() {
    cynic_codegen::register_schema("concentrated-liquidity-amm-subgraph")
        .from_sdl_file("../commons/subgraphs/amms/concentrated-liquidity.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../commons/subgraphs/metrom.graphql")
        .unwrap();
}
