fn main() {
    println!("cargo:rerun-if-changed=../subgraph-schemas");

    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../subgraph-schemas/amm.graphql")
        .unwrap();
}
