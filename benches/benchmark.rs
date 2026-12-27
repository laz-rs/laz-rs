#[macro_use]
extern crate criterion;
extern crate laz;

use criterion::Criterion;

use laz::las::file::QuickHeader;
use laz::las::v2;
use laz::packers::Packable;
use laz::record::{RecordCompressor, SequentialPointRecordCompressor};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};

/*
fn point0_v2_compression_benchmark(c: &mut Criterion) {
    c.bench_function("point0_v2_compression", |b| {
        let mut test_file = std::io::BufReader::new(std::fs::File::open("tests/data/point10.laz").unwrap());
        let hdr = QuickHeader::read_from(&mut test_file).unwrap();
        test_file.seek(SeekFrom::Start(hdr.offset_to_points as u64)).unwrap();
        let mut points_data = Vec::<u8>::new();
        test_file.read_to_end(&mut points_data).unwrap();

        let mut raw_pts_iter = points_data.windows(hdr.point_size as usize).cycle();
        let mut encoder = ArithmeticEncoder::new(Cursor::new(Vec::<u8>::new()));

        let mut point0_compressor = LasPoint0Compressor::default();

        point0_compressor.compress_first(encoder.out_stream().get_mut(), raw_pts_iter.next().unwrap());

       b.iter(|| point0_compressor.compress_with(&mut encoder, raw_pts_iter.next().unwrap()).unwrap());
    });
}
*/

struct RawPointsData {
    point_size: usize,
    points_data: Vec<u8>,
}

impl RawPointsData {
    fn cycling_iterator(&self) -> std::iter::Cycle<std::slice::ChunksExact<'_, u8>> {
        self.points_data.chunks_exact(self.point_size).cycle()
    }
}

fn get_raw_points_data(path: &str) -> RawPointsData {
    let mut test_file = BufReader::new(File::open(path).unwrap());
    let hdr = QuickHeader::read_from(&mut test_file).unwrap();
    test_file
        .seek(SeekFrom::Start(hdr.offset_to_points as u64))
        .unwrap();
    let mut points_data = Vec::<u8>::new();
    test_file.read_to_end(&mut points_data).unwrap();
    RawPointsData {
        point_size: hdr.point_size as usize,
        points_data,
    }
}

fn point_0_v2_record_compression_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point10.las");

    let mut record_compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(v2::LasPoint0Compressor::default());

    c.bench_function("point_0_v2_compression", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| record_compressor.compress_next(raw_pts_iter.next().unwrap()));
    });
}

fn point_1_v2_record_compression_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point-time.las");

    let mut record_compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(v2::LasPoint0Compressor::default());
    record_compressor.add_field_compressor(v2::GpsTimeCompressor::default());

    c.bench_function("point_1_v2_compression", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| record_compressor.compress_next(raw_pts_iter.next().unwrap()));
    });
}

fn point_2_v2_record_compression_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point-color.las");

    let mut record_compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(v2::LasPoint0Compressor::default());
    record_compressor.add_field_compressor(v2::LasRGBCompressor::default());

    c.bench_function("point_1_v2_compression", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| record_compressor.compress_next(raw_pts_iter.next().unwrap()));
    });
}

fn point_3_v2_record_compression_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point-time-color.las");

    let mut record_compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(v2::LasPoint0Compressor::default());
    record_compressor.add_field_compressor(v2::GpsTimeCompressor::default());
    record_compressor.add_field_compressor(v2::LasRGBCompressor::default());

    c.bench_function("point_1_v2_compression", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| record_compressor.compress_next(raw_pts_iter.next().unwrap()));
    });
}

fn point_0_unpack_checked_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point10.las");
    c.bench_function("point_0_unpack_checked", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| {
            let _point = laz::las::point0::Point0::unpack_from(raw_pts_iter.next().unwrap());
        });
    });
}

fn point_0_unpack_unchecked_benchmark(c: &mut Criterion) {
    let raw_points_data = get_raw_points_data("tests/data/point10.las");
    c.bench_function("point_0_unpack_checked", move |b| {
        let mut raw_pts_iter = raw_points_data.cycling_iterator();
        b.iter(|| unsafe {
            let _point =
                laz::las::point0::Point0::unpack_from_unchecked(raw_pts_iter.next().unwrap());
        });
    });
}

criterion_group!(
    version_2_point_formats,
    point_0_v2_record_compression_benchmark,
    point_1_v2_record_compression_benchmark,
    point_2_v2_record_compression_benchmark,
    point_3_v2_record_compression_benchmark
);

fn decompression_benchmark(c: &mut Criterion) {
    // Generated points whose coordinates and intensity vary, so that the symbols
    // are not trivial to predict.
    const NUM_POINTS: usize = 100_000;
    for format_id in [0u8, 1, 3, 6, 7] {
        let items = laz::LazItemRecordBuilder::default_for_point_format_id(format_id, 0).unwrap();
        let vlr = laz::LazVlr::from_laz_items(items);
        let point_size = vlr.items_size() as usize;
        let mut points = vec![0u8; NUM_POINTS * point_size];
        let mut state = 1u32;
        for (i, point) in points.chunks_exact_mut(point_size).enumerate() {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let noise = (state >> 16) as i32;
            let xyz = [i as i32 * 40 + noise % 64, noise % 512, noise % 2048];
            for (dst, value) in point.chunks_exact_mut(4).zip(xyz) {
                dst.copy_from_slice(&value.to_le_bytes());
            }
            point[12..14].copy_from_slice(&((noise % 1024) as u16).to_le_bytes());
            // One return of one
            point[14] = if format_id >= 6 { 0x11 } else { 0x09 };
        }

        let mut compressed = Cursor::new(Vec::<u8>::new());
        laz::compress_buffer(&mut compressed, &points, vlr.clone()).unwrap();
        let compressed = compressed.into_inner();

        c.bench_function(&format!("decompress_point_format_{format_id}"), |b| {
            b.iter(|| {
                laz::decompress_buffer(&compressed, &mut points, vlr.clone()).unwrap();
            });
        });
    }
}

criterion_group!(
    name = decompression;
    config = Criterion::default().sample_size(20);
    targets = decompression_benchmark
);

criterion_group!(
    fields_unpacking,
    point_0_unpack_checked_benchmark,
    point_0_unpack_unchecked_benchmark
);

criterion_main!(version_2_point_formats, decompression, fields_unpacking);
