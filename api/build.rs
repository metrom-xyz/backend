fn main() {
    println!("cargo:rerun-if-changed=../subgraphs");

    cynic_codegen::register_schema("metrom-subgraph")
        .from_sdl_file("../subgraphs/metrom.graphql")
        .unwrap();
}
