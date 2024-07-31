fn main() {
    println!("cargo:rerun-if-changed=../schemas/subgraphs");

    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../schemas/subgraphs/amm.graphql")
        .unwrap();

    cynic_codegen::register_schema("blocks-subgraph")
        .from_sdl_file("../schemas/subgraphs/blocks.graphql")
        .unwrap();
}
