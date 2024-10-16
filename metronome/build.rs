fn main() {
    println!("cargo:rerun-if-changed=../subgraphs");

    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../subgraphs/amm.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../subgraphs/blocks.graphql")
        .unwrap();

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraphs/metrom.graphql")
        .unwrap();
}
