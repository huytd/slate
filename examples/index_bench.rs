#![allow(dead_code)]
#[path = "../src/symbols.rs"] mod symbols;
fn main() {
    let root = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let t = std::time::Instant::now();
    let files = symbols::list_files(&root).unwrap();
    let t1 = t.elapsed();
    let idx = symbols::index_workspace(&root).unwrap();
    println!("{} files in {:?}; {} symbols in {} files in {:?}", files.len(), t1, idx.len(), idx.by_file.len(), t.elapsed() - t1);
    let mut kinds = std::collections::BTreeMap::new();
    for s in idx.iter() { *kinds.entry(s.kind.label()).or_insert(0) += 1; }
    println!("{kinds:?}");
    for name in ["Galley", "layout_job", "show_viewport", "Context"] {
        let d = idx.definitions(name, None);
        println!("{name}: {} defs, first: {:?}", d.len(), d.first().map(|s| format!("{}:{} {}", s.path, s.line+1, s.kind.label())));
    }
}
