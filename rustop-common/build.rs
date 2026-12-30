//! Writes the table of the files in `schemes/` (`BUILTIN`), which the tests read.

fn main() {
    println!("cargo:rerun-if-changed=schemes");
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap() + "/schemes";
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            Some(
                e.unwrap()
                    .file_name()
                    .to_str()?
                    .strip_suffix(".yaml")?
                    .to_owned(),
            )
        })
        .collect();
    ids.sort();
    let rows: String = ids
        .iter()
        .map(|id| {
            format!(
                "({id:?}, include_str!({:?})),\n",
                format!("{dir}/{id}.yaml")
            )
        })
        .collect();
    let out = std::env::var("OUT_DIR").unwrap() + "/builtin.rs";
    std::fs::write(out, format!("&[\n{rows}]")).unwrap();
}
