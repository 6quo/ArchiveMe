//! `cargo run --release --example bench -- <folder> <output folder> <level>`

use archiveme_core::{archive, catalog::Locations, estimate, plan};
use std::{path::Path, sync::atomic::AtomicBool, time::Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, folder, out, level] = args.as_slice() else {
        panic!("usage: bench <folder> <out> <level>")
    };
    let level = serde_json::from_value(level.as_str().into()).expect("store, fast, normal or max");
    let cancel = AtomicBool::new(false);
    let selection = plan::Selection { folders: vec![folder.into()], ..Default::default() };
    let clock = Instant::now();
    let plan = plan::build(&selection, &Locations::from_system().unwrap(), Path::new(out), &cancel)
        .unwrap();
    println!("scan     {:?}: {} files, {} bytes", clock.elapsed(), plan.files.len(), plan.bytes);
    let clock = Instant::now();
    let guess = estimate::estimate(&plan, level);
    println!("estimate {:?}: {guess:?}", clock.elapsed());
    let report = archive::create(plan, Path::new(out), "bench", level, &cancel, &|_| {}).unwrap();
    println!(
        "create   {:.2}s: {} bytes, {} issues",
        report.seconds,
        report.archive_bytes,
        report.issues.len()
    );
}
