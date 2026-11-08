//! Corrupts valid LAZ data and decompresses it with one of the APIs,
//! which must return an error instead of panicking or aborting.
#![no_main]

use std::io::Cursor;

use laz::{
    DecompressionSelection, LasZipAppender, LasZipDecompressor, LazVlr, ParLasZipAppender,
    ParLasZipDecompressor,
};
use laz_fuzz::{seeds, Patch};
use libfuzzer_sys::arbitrary::{self, Arbitrary};
use libfuzzer_sys::fuzz_target;

/// Bigger points are valid, but the extra bytes (de)compressors allocate memory
/// for each byte, which makes fuzzing slow.
const MAX_POINT_SIZE: usize = 1024;
/// Limits the time spent on one input, (the chunks of the seeds have at most 200 points)
const MAX_POINTS: usize = 1000;

#[derive(Debug, Arbitrary)]
enum Api {
    Sequential,
    Selective(u32),
    Seek,
    DecompressBuffer,
    ParDecompressBuffer,
    ParDecompressor { points_per_call: u16 },
    Appender,
    ParAppender,
}

#[derive(Debug, Arbitrary)]
struct Input {
    seed: u8,
    patches: Vec<Patch>,
    api: Api,
    num_points: u16,
    seek_index: u32,
}

fuzz_target!(|input: Input| {
    let seeds = seeds();
    let seed = &seeds[usize::from(input.seed) % seeds.len()];
    let (vlr_data, data) = seed.patched(&input.patches);
    let Ok(vlr) = LazVlr::read_from(vlr_data.as_slice()) else {
        return;
    };
    let point_size = vlr.items_size() as usize;
    if point_size > MAX_POINT_SIZE {
        return;
    }
    let num_points = usize::from(input.num_points).min(MAX_POINTS);
    let mut points = vec![0u8; num_points * point_size];

    match input.api {
        Api::Sequential => {
            if let Ok(mut decompressor) = LasZipDecompressor::new(Cursor::new(&data), vlr) {
                let _ = decompressor.decompress_many(&mut points);
            }
        }
        Api::Selective(selection) => {
            let selection = DecompressionSelection(selection);
            if let Ok(mut decompressor) =
                LasZipDecompressor::selective(Cursor::new(&data), vlr, selection)
            {
                let _ = decompressor.decompress_many(&mut points);
            }
        }
        Api::Seek => {
            if let Ok(mut decompressor) = LasZipDecompressor::new(Cursor::new(&data), vlr) {
                if decompressor.seek(input.seek_index.into()).is_ok() {
                    let _ = decompressor.decompress_many(&mut points);
                }
            }
        }
        Api::DecompressBuffer => {
            let _ = laz::decompress_buffer(&data, &mut points, vlr);
        }
        Api::ParDecompressBuffer => {
            let _ = laz::par_decompress_buffer(&data, &mut points, &vlr);
        }
        Api::ParDecompressor { points_per_call } => {
            if let Ok(mut decompressor) = ParLasZipDecompressor::new(Cursor::new(&data), vlr) {
                let bytes_per_call = usize::from(points_per_call).max(1) * point_size;
                for part in points.chunks_mut(bytes_per_call) {
                    if decompressor.decompress_many(part).is_err() {
                        break;
                    }
                }
                if decompressor.seek(input.seek_index.into()).is_ok() {
                    let _ = decompressor.decompress_many(&mut points);
                }
            }
        }
        Api::Appender => {
            let _ = (|| -> laz::Result<()> {
                let mut appender = LasZipAppender::new(Cursor::new(data), vlr, num_points as u64)?;
                appender.compress_many(&points)?;
                appender.done()
            })();
        }
        Api::ParAppender => {
            let _ = (|| -> laz::Result<()> {
                let variable_size_chunks = vlr.uses_variable_size_chunks();
                let mut appender =
                    ParLasZipAppender::new(Cursor::new(data), vlr, num_points as u64)?;
                // compress_many is only for fixed-size chunks
                if variable_size_chunks {
                    appender.compress_chunks([points.as_slice()])?;
                } else {
                    appender.compress_many(&points)?;
                }
                appender.done()
            })();
        }
    }
});
