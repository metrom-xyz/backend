fn main() {
    println!("cargo:rerun-if-changed=../subgraph-schemas");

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
