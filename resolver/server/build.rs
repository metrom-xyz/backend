fn main() {
    println!("cargo:rerun-if-changed=../../subgraphs");

    cynic_codegen::register_schema("amm-subgraph")
        .from_sdl_file("../../subgraphs/amm.graphql")
        .unwrap();
}
