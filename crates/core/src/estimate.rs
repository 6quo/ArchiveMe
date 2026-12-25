//! Predicts archive size and duration by compressing a small sample of the
//! actual files, rather than assuming a fixed ratio.

use crate::{
    archive::{Level, compresses_well, worker_count},
    plan::Plan,
};
use serde::Serialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    time::{Duration, Instant},
};
use zip::{
    CompressionMethod,
    write::{PreparedZipFile, SimpleFileOptions},
};

const SAMPLES: u64 = 64;
const SAMPLE_BYTES: u64 = 256 * 1024;
const BUDGET: Duration = Duration::from_millis(1500);
/// What each file costs whatever its size, mostly the antivirus inspecting it.
/// Measured with Microsoft Defender on; more threads barely help.
const PER_FILE_SECONDS: f64 = 0.0008;
/// ZIP headers, on top of the entry's name, which is written twice.
const PER_FILE_BYTES: usize = 30 + 46 + 40;
const COPY_BYTES_PER_SECOND: f64 = 400e6;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Estimate {
    pub bytes: u64,
    pub seconds: f64,
}

pub fn estimate(plan: &Plan, level: Level) -> Estimate {
    // Writing the archive, then reading it back for verification.
    let copy = |bytes: f64| 2.0 * bytes / COPY_BYTES_PER_SECOND;
    let workers = worker_count() as f64;
    let overhead = plan.files.len() as f64 * PER_FILE_SECONDS;
    let headers: usize = plan.files.iter().map(|f| PER_FILE_BYTES + 2 * f.archive_path.len()).sum();
    let stored_whole = Estimate {
        bytes: plan.bytes + headers as u64,
        seconds: copy(plan.bytes as f64) + overhead,
    };

    let compressible: Vec<_> =
        plan.files.iter().filter(|f| f.size > 0 && compresses_well(&f.path)).collect();
    let compressible_bytes: u64 = compressible.iter().map(|f| f.size).sum();
    let stored = plan.bytes - compressible_bytes;
    if level == Level::Store || compressible_bytes == 0 {
        return stored_whole;
    }

    // Sample at regular byte offsets so big files weigh as much as they should.
    let stride = (compressible_bytes / SAMPLES).max(1);
    let started = Instant::now();
    let (mut read, mut spent) = (0u64, Duration::ZERO);
    // Every sample stands for `stride` bytes, however short its file is.
    let (mut ratios, mut samples) = (0.0, 0.0);
    let (mut passed, mut next) = (0u64, stride / 2);
    let mut buffer = Vec::new();
    for file in compressible {
        while next < passed + file.size && started.elapsed() < BUDGET {
            buffer.clear();
            let offset = (next - passed).min(file.size.saturating_sub(SAMPLE_BYTES));
            next += stride;
            if sample(&file.path, offset, &mut buffer).is_err() || buffer.is_empty() {
                continue;
            }
            let clock = Instant::now();
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .compression_level(level.deflate());
            if let Ok(prepared) = PreparedZipFile::from_data("sample", options, &buffer) {
                spent += clock.elapsed();
                read += buffer.len() as u64;
                ratios += prepared.compressed_size() as f64 / buffer.len() as f64;
                samples += 1.0;
            }
        }
        passed += file.size;
    }
    if read == 0 {
        return stored_whole;
    }
    let ratio = (ratios / samples).min(1.0);
    let bytes = stored + headers as u64 + (compressible_bytes as f64 * ratio) as u64;
    let speed = read as f64 / spent.as_secs_f64().max(1e-6);
    Estimate {
        bytes,
        seconds: compressible_bytes as f64 / (speed * workers) + copy(bytes as f64) + overhead,
    }
}

fn sample(path: &std::path::Path, offset: u64, buffer: &mut Vec<u8>) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    // Do not download cloud files just to guess their size.
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    if path.metadata()?.file_attributes() & RECALL_ON_DATA_ACCESS != 0 {
        return Ok(());
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    file.take(SAMPLE_BYTES).read_to_end(buffer)?;
    buffer.flush()
}
