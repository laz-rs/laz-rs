//! Compresses arbitrary points, decompresses them, and checks they are the same.
#![no_main]

use std::io::Cursor;

use laz::{LasZipCompressor, LasZipDecompressor, LazVlrBuilder};
use laz_fuzz::{item_records, make_wavepackets_lossless};
use libfuzzer_sys::arbitrary::{self, Arbitrary};
use libfuzzer_sys::fuzz_target;

/// Limits the time spent on one input
const MAX_POINTS: usize = 2000;

#[derive(Debug, Arbitrary)]
enum Chunks {
    Fixed(u16),
    /// Number of points of each chunk, the remaining points form the last chunk
    Variable(Vec<u16>),
}

#[derive(Debug, Arbitrary)]
struct Input {
    items: u8,
    chunks: Chunks,
    points: Vec<u8>,
}

fuzz_target!(|input: Input| {
    let records = item_records();
    let items = &records[usize::from(input.items) % records.len()];
    let builder = LazVlrBuilder::new(items.clone());
    let vlr = match input.chunks {
        Chunks::Fixed(chunk_size) => builder
            .with_fixed_chunk_size(u32::from(chunk_size).max(1))
            .build(),
        Chunks::Variable(_) => builder.with_variable_chunk_size().build(),
    };
    let point_size = vlr.items_size() as usize;
    let num_points = (input.points.len() / point_size).min(MAX_POINTS);
    let mut points = input.points;
    points.truncate(num_points * point_size);
    make_wavepackets_lossless(items, &mut points, point_size);

    let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
    match &input.chunks {
        Chunks::Fixed(_) => compressor.compress_many(&points).unwrap(),
        Chunks::Variable(chunk_sizes) => {
            let mut rest = points.as_slice();
            for &chunk_size in chunk_sizes {
                if rest.is_empty() {
                    break;
                }
                let num_bytes = (usize::from(chunk_size).max(1) * point_size).min(rest.len());
                let (chunk, tail) = rest.split_at(num_bytes);
                compressor.compress_chunks([chunk]).unwrap();
                rest = tail;
            }
            if !rest.is_empty() {
                compressor.compress_chunks([rest]).unwrap();
            }
        }
    }
    compressor.done().unwrap();
    let compressed = compressor.into_inner().into_inner();

    let mut decompressed = vec![0u8; points.len()];
    let mut decompressor =
        LasZipDecompressor::new(Cursor::new(compressed.as_slice()), vlr.clone()).unwrap();
    decompressor.decompress_many(&mut decompressed).unwrap();
    assert!(decompressed == points, "sequential roundtrip");

    decompressed.fill(0);
    laz::par_decompress_buffer(&compressed, &mut decompressed, &vlr).unwrap();
    assert!(decompressed == points, "parallel decompression");

    if let Chunks::Fixed(_) = input.chunks {
        let mut compressed = Cursor::new(vec![]);
        laz::par_compress_buffer(&mut compressed, &points, &vlr).unwrap();
        decompressed.fill(0);
        laz::par_decompress_buffer(compressed.get_ref(), &mut decompressed, &vlr).unwrap();
        assert!(decompressed == points, "parallel roundtrip");
    }
});
