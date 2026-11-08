use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::Cursor;
use std::io::{Read, Seek, SeekFrom};

use crate::las::gps::{v2::GpsTimeCompressor, v2::GpsTimeDecompressor, GpsTime};
use crate::las::point0::{v2::LasPoint0Compressor, v2::LasPoint0Decompressor, Point0};
use crate::las::rgb::{v2::LasRGBCompressor, v2::LasRGBDecompressor, RGB};
use crate::las::v1;
use crate::packers::Packable;
use crate::record::{FieldCompressor, FieldDecompressor};
use crate::record::{
    LayeredFieldCompressor, LayeredFieldDecompressor, LayeredPointRecordCompressor,
    LayeredPointRecordDecompressor, RecordCompressor, RecordDecompressor,
    SequentialPointRecordCompressor, SequentialPointRecordDecompressor,
};

/// Allocator that fails any allocation bigger than [`MAX_ALLOCATION`].
///
/// Corrupted data can claim sizes (chunk sizes, layer sizes, number of chunks...)
/// much bigger than what can be allocated. With this allocator, trying to allocate
/// such a size aborts the test binary, independently of how much memory
/// the machine running the tests has, while fallible allocations get an error.
struct LimitedAllocator;

const MAX_ALLOCATION: usize = 1 << 30;

unsafe impl GlobalAlloc for LimitedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MAX_ALLOCATION {
            return std::ptr::null_mut();
        }
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: LimitedAllocator = LimitedAllocator;

#[test]
fn test_compression_decompression_of_point_10() {
    let mut compressor =
        SequentialPointRecordCompressor::new(std::io::Cursor::new(Vec::<u8>::new()));
    compressor.add_field_compressor(LasPoint0Compressor::default());

    let n: i32 = 10000;
    let mut buf = [0u8; 20];
    for i in 0..n {
        let point = Point0 {
            x: i,
            y: i + 1000,
            z: i + 10000,
            intensity: (i + (1 << 15)) as u16,
            return_number: ((i >> 3) & 0x7) as u8,
            number_of_returns_of_given_pulse: (i & 0x7) as u8,
            scan_direction_flag: (i & 1) != 0,
            edge_of_flight_line: ((i + 1) & 1) != 0,
            classification: (i % 256) as u8,
            scan_angle_rank: (i % 128) as i8,
            user_data: ((i >> 4) % 256) as u8,
            point_source_id: (i * 30 % (1 << 16)) as u16,
        };

        point.pack_into(&mut buf);
        compressor.compress_next(&buf).unwrap();
    }
    compressor.done().unwrap();

    let compressed_data = compressor.into_inner().into_inner();

    let mut decompressor =
        SequentialPointRecordDecompressor::new(std::io::Cursor::new(compressed_data));
    decompressor.add_field_decompressor(LasPoint0Decompressor::default());

    for i in 0..n {
        decompressor.decompress_next(&mut buf).unwrap();
        let point = Point0::unpack_from(&buf);

        let expected_point = Point0 {
            x: i,
            y: i + 1000,
            z: i + 10000,
            intensity: (i + (1 << 15)) as u16,
            return_number: ((i >> 3) & 0x7) as u8,
            number_of_returns_of_given_pulse: (i & 0x7) as u8,
            scan_direction_flag: (i & 1) != 0,
            edge_of_flight_line: ((i + 1) & 1) != 0,
            classification: (i % 256) as u8,
            scan_angle_rank: (i % 128) as i8,
            user_data: ((i >> 4) % 256) as u8,
            point_source_id: (i * 30 % (1 << 16)) as u16,
        };

        assert_eq!(point, expected_point);
    }
}

#[test]
fn test_rgb() {
    let mut compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));

    compressor.add_field_compressor(LasRGBCompressor::default());

    let n = 10000;

    let mut buf = [0u8; 6];
    for i in 0..n {
        let rgb = RGB {
            red: (i + 1000) % 65535,
            green: (i + 5000) % 65535,
            blue: (i + 10000) % 65535,
        };

        rgb.pack_into(&mut buf);
        compressor.compress_next(&buf).unwrap();
    }
    compressor.done().unwrap();
    let compressed_data = compressor.into_inner().into_inner();

    let mut decompressor =
        SequentialPointRecordDecompressor::new(std::io::Cursor::new(compressed_data));
    decompressor.add_field_decompressor(LasRGBDecompressor::default());

    for i in 0..n {
        let expected_rgb = RGB {
            red: (i + 1000) % 65535,
            green: (i + 5000) % 65535,
            blue: (i + 10000) % 65535,
        };

        decompressor.decompress_next(&mut buf).unwrap();
        let rgb = RGB::unpack_from(&buf);

        assert_eq!(rgb, expected_rgb);
    }
}

#[test]
fn test_gps_time() {
    let mut compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    compressor.add_field_compressor(GpsTimeCompressor::default());

    let n = 10000;

    let mut buf = [0u8; std::mem::size_of::<i64>()];
    for i in 0..n {
        let gps_time = GpsTime {
            value: (i + 48741) % std::i64::MAX,
        };
        gps_time.pack_into(&mut buf);

        compressor.compress_next(&buf).unwrap();
    }
    compressor.done().unwrap();

    let compressed_data = compressor.into_inner().into_inner();

    let mut decompressor = SequentialPointRecordDecompressor::new(Cursor::new(compressed_data));
    decompressor.add_field_decompressor(GpsTimeDecompressor::default());

    for i in 0..n {
        let expected_gps_time = GpsTime {
            value: (i + 48741) % std::i64::MAX,
        };
        decompressor.decompress_next(&mut buf).unwrap();
        let gps_time = GpsTime::unpack_from(&buf);
        assert_eq!(expected_gps_time, gps_time);
    }
}

const LAS_HEADER_SIZE: u64 = 227;
const NUM_POINTS: usize = 1065;
const VLR_HEADER_SIZE: u64 = 54;

macro_rules! loop_test_on_buffer {
    ($test_name:ident, $source_las:expr, $point_size:expr, $point_start:expr, $field_compressors:expr, $field_decompressors:expr) => {
        #[test]
        fn $test_name() {
            use crate::record::RecordCompressor;
            use crate::record::RecordDecompressor;
            let mut las_file = File::open($source_las).unwrap();
            las_file.seek(SeekFrom::Start($point_start)).unwrap();

            let mut expected_buf = [0u8; $point_size];

            let mut compressor =
                SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
            for c in $field_compressors {
                compressor.add_boxed_compressor(c);
            }

            for _ in 0..NUM_POINTS {
                las_file.read_exact(&mut expected_buf).unwrap();
                compressor.compress_next(&expected_buf).unwrap();
            }
            compressor.done().unwrap();

            let mut compression_output = compressor.into_inner();
            compression_output.set_position(0);

            let mut decompressor = SequentialPointRecordDecompressor::new(compression_output);
            for d in $field_decompressors {
                decompressor.add_boxed_decompressor(d);
            }

            let mut buf = [0u8; $point_size];
            las_file.seek(SeekFrom::Start($point_start)).unwrap();
            for i in 0..NUM_POINTS {
                las_file.read_exact(&mut expected_buf).unwrap();
                decompressor
                    .decompress_next(&mut buf)
                    .expect(&format!("Failed to decompress point {}", i));

                let mut s;
                let mut e = 0;
                for j in 0..$point_size / 32 {
                    s = j * 32;
                    e = (j + 1) * 32;
                    assert_eq!(
                        buf[s..e],
                        expected_buf[s..e],
                        "Buffers[{}..{}] for point {} are not eq!",
                        s,
                        e,
                        i
                    );
                }
                assert_eq!(buf[e..], expected_buf[e..]);
            }
        }
    };
}

macro_rules! vec_of_boxed_buffer_compressors {
    ($($x: expr),*) => {{
        let mut vector = Vec::new();
        $(vector.push(Box::new($x) as Box<dyn FieldCompressor<_> + Send + Sync>);)*
        vector
    }}
}

macro_rules! vec_of_boxed_buffer_decompressors {
    ($($x: expr),*) => {{
        let mut vector = Vec::new();
        $(vector.push(Box::new($x) as Box<dyn FieldDecompressor<_> + Send + Sync>);)*
        vector
    }}
}

loop_test_on_buffer!(
    test_point_0_buffer,
    "tests/data/point10.las",
    20,
    LAS_HEADER_SIZE,
    vec_of_boxed_buffer_compressors![v1::LasPoint0Compressor::default()],
    vec_of_boxed_buffer_decompressors![v1::LasPoint0Decompressor::default()]
);

loop_test_on_buffer!(
    test_point_1_buffer,
    "tests/data/point-time.las",
    28,
    LAS_HEADER_SIZE,
    vec_of_boxed_buffer_compressors![
        v1::LasPoint0Compressor::default(),
        v1::LasGpsTimeCompressor::default()
    ],
    vec_of_boxed_buffer_decompressors![
        v1::LasPoint0Decompressor::default(),
        v1::LasGpsTimeDecompressor::default()
    ]
);

loop_test_on_buffer!(
    test_point_2_buffer,
    "tests/data/point-color.las",
    26,
    LAS_HEADER_SIZE,
    vec_of_boxed_buffer_compressors![
        v1::LasPoint0Compressor::default(),
        v1::LasRGBCompressor::default()
    ],
    vec_of_boxed_buffer_decompressors![
        v1::LasPoint0Decompressor::default(),
        v1::LasRGBDecompressor::default()
    ]
);

loop_test_on_buffer!(
    test_point_3_buffer,
    "tests/data/point-time-color.las",
    34,
    LAS_HEADER_SIZE,
    vec_of_boxed_buffer_compressors![
        v1::LasPoint0Compressor::default(),
        v1::LasGpsTimeCompressor::default(),
        v1::LasRGBCompressor::default()
    ],
    vec_of_boxed_buffer_decompressors![
        v1::LasPoint0Decompressor::default(),
        v1::LasGpsTimeDecompressor::default(),
        v1::LasRGBDecompressor::default()
    ]
);

loop_test_on_buffer!(
    test_point_3_extra_bytes_buffer,
    "tests/data/extra-bytes.las",
    61,
    LAS_HEADER_SIZE + VLR_HEADER_SIZE + (5 * 192),
    vec_of_boxed_buffer_compressors![
        v1::LasPoint0Compressor::default(),
        v1::LasGpsTimeCompressor::default(),
        v1::LasRGBCompressor::default(),
        v1::LasExtraByteCompressor::new(27)
    ],
    vec_of_boxed_buffer_decompressors![
        v1::LasPoint0Decompressor::default(),
        v1::LasGpsTimeDecompressor::default(),
        v1::LasRGBDecompressor::default(),
        v1::LasExtraByteDecompressor::new(27)
    ]
);

/// GPS times are compressed as the difference of their f64 bit patterns
/// reinterpreted as i64, going from a negative to a positive time
/// overflows that difference.
fn gps_times_crossing_zero() -> Vec<GpsTime> {
    (-20..=20)
        .map(|i| i as f64 * 0.25)
        .chain((1..=20).flat_map(|i| [-(i as f64), i as f64]))
        .map(GpsTime::from)
        .collect()
}

/// GPS times cycling through 4 sequences far apart from each other,
/// once the 4 sequences exist, every time is encoded as a sequence switch
/// followed by the time.
fn gps_times_interleaved_sequences() -> Vec<GpsTime> {
    (0..200i64)
        .map(|i| GpsTime::from(((i % 4) << 40) + i * 1000))
        .collect()
}

fn check_gps_time_roundtrip<C, D>(compressor: C, decompressor: D, gps_times: &[GpsTime])
where
    C: FieldCompressor<Cursor<Vec<u8>>> + Send + Sync + 'static,
    D: FieldDecompressor<Cursor<Vec<u8>>> + Send + Sync + 'static,
{
    let mut record_compressor = SequentialPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(compressor);

    let mut buf = [0u8; std::mem::size_of::<i64>()];
    for gps_time in gps_times {
        gps_time.pack_into(&mut buf);
        record_compressor.compress_next(&buf).unwrap();
    }
    record_compressor.done().unwrap();

    let compressed_data = record_compressor.into_inner().into_inner();
    let mut record_decompressor =
        SequentialPointRecordDecompressor::new(Cursor::new(compressed_data));
    record_decompressor.add_field_decompressor(decompressor);

    for expected in gps_times {
        record_decompressor.decompress_next(&mut buf).unwrap();
        assert_eq!(*expected, GpsTime::unpack_from(&buf));
    }
}

#[test]
fn test_gps_time_v1_crossing_zero() {
    check_gps_time_roundtrip(
        v1::LasGpsTimeCompressor::default(),
        v1::LasGpsTimeDecompressor::default(),
        &gps_times_crossing_zero(),
    );
}

#[test]
fn test_gps_time_v2_crossing_zero() {
    check_gps_time_roundtrip(
        GpsTimeCompressor::default(),
        GpsTimeDecompressor::default(),
        &gps_times_crossing_zero(),
    );
}

#[test]
fn test_gps_time_v2_sequence_switches() {
    check_gps_time_roundtrip(
        GpsTimeCompressor::default(),
        GpsTimeDecompressor::default(),
        &gps_times_interleaved_sequences(),
    );
}

fn check_point6_gps_time_roundtrip<C, D>(compressor: C, decompressor: D, gps_times: &[GpsTime])
where
    C: LayeredFieldCompressor<Cursor<Vec<u8>>> + Send + Sync + 'static,
    D: LayeredFieldDecompressor<Cursor<Vec<u8>>> + Send + Sync + 'static,
{
    const POINT_SIZE: usize = 30;

    let points: Vec<[u8; POINT_SIZE]> = gps_times
        .iter()
        .map(|gps_time| {
            let mut point = [0u8; POINT_SIZE];
            // return 1 of 1
            point[14] = 0x11;
            gps_time.pack_into(&mut point[22..]);
            point
        })
        .collect();

    let mut record_compressor = LayeredPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    record_compressor.add_field_compressor(compressor);
    for point in &points {
        record_compressor.compress_next(point).unwrap();
    }
    record_compressor.done().unwrap();

    let compressed_data = record_compressor.into_inner().into_inner();
    let mut record_decompressor = LayeredPointRecordDecompressor::new(Cursor::new(compressed_data));
    record_decompressor.add_field_decompressor(decompressor);

    let mut point = [0u8; POINT_SIZE];
    for expected in &points {
        record_decompressor.decompress_next(&mut point).unwrap();
        assert_eq!(*expected, point);
    }
}

#[test]
fn test_point6_v3_gps_time_sequence_switches() {
    check_point6_gps_time_roundtrip(
        crate::las::v3::LasPoint6Compressor::default(),
        crate::las::v3::LasPoint6Decompressor::default(),
        &gps_times_interleaved_sequences(),
    );
}

#[test]
fn test_point6_v4_gps_time_sequence_switches() {
    check_point6_gps_time_roundtrip(
        crate::las::v4::LasPoint6Compressor::default(),
        crate::las::v4::LasPoint6Decompressor::default(),
        &gps_times_interleaved_sequences(),
    );
}

/// A valid arithmetic stream always starts with a value below the
/// decoder's initial length (`0xFFFF_FFFF`). A malformed chunk whose
/// first 4 bytes are all `0xFF` must be reported as an error,
/// not lead to an out of bounds panic later in `decode_symbol`.
#[test]
fn test_layered_init_bytes_not_below_length() {
    use crate::las::v3::{LasPoint6Compressor, LasPoint6Decompressor};

    const POINT_SIZE: usize = 30;
    const NUM_POINTS: usize = 50;

    let mut compressor = LayeredPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    compressor.add_field_compressor(LasPoint6Compressor::default());
    let mut point = [0u8; POINT_SIZE];
    for i in 0..NUM_POINTS {
        for (j, byte) in point.iter_mut().enumerate() {
            *byte = (i * 31 + j * 7) as u8;
        }
        compressor.compress_next(&point).unwrap();
    }
    compressor.done().unwrap();
    let mut chunk = compressor.into_inner().into_inner();

    // first point, point count, then the 9 layer sizes of point6
    let first_layer_start = POINT_SIZE + 4 + 9 * 4;
    chunk[first_layer_start..first_layer_start + 4].fill(0xFF);

    let mut decompressor = LayeredPointRecordDecompressor::new(Cursor::new(chunk));
    decompressor.add_field_decompressor(LasPoint6Decompressor::default());
    let result = (0..NUM_POINTS).try_for_each(|_| decompressor.decompress_next(&mut point));
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

/// The number of chunks of the chunk table comes from the data,
/// memory must not be reserved for chunks that are not there.
#[test]
fn test_chunk_table_huge_number_of_chunks() {
    use crate::laszip::{ChunkTable, ChunkTableEntry};

    let mut chunk_table = ChunkTable::default();
    for _ in 0..3 {
        chunk_table.push(ChunkTableEntry {
            point_count: 50_000,
            byte_count: 1234,
        });
    }
    let mut data = Vec::<u8>::new();
    chunk_table.write(&mut data, false).unwrap();
    // version, then number of chunks
    data[4..8].copy_from_slice(&u32::MAX.to_le_bytes());

    let err = ChunkTable::read(&mut Cursor::new(data), false).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
}

/// The size of each layer comes from the data,
/// memory must not be allocated for bytes that are not there.
#[test]
fn test_layered_huge_layer_size() {
    use crate::las::v3::{LasPoint6Compressor, LasPoint6Decompressor};

    const POINT_SIZE: usize = 30;
    const NUM_POINTS: usize = 50;

    let mut compressor = LayeredPointRecordCompressor::new(Cursor::new(Vec::<u8>::new()));
    compressor.add_field_compressor(LasPoint6Compressor::default());
    let mut point = [0u8; POINT_SIZE];
    for i in 0..NUM_POINTS {
        for (j, byte) in point.iter_mut().enumerate() {
            *byte = (i * 31 + j * 7) as u8;
        }
        compressor.compress_next(&point).unwrap();
    }
    compressor.done().unwrap();
    let mut chunk = compressor.into_inner().into_inner();

    // first point, point count, then the first layer size
    let first_layer_size_start = POINT_SIZE + 4;
    chunk[first_layer_size_start..first_layer_size_start + 4]
        .copy_from_slice(&u32::MAX.to_le_bytes());

    let mut decompressor = LayeredPointRecordDecompressor::new(Cursor::new(chunk));
    decompressor.add_field_decompressor(LasPoint6Decompressor::default());
    let err = decompressor.decompress_next(&mut point).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
}

/// The items describe the point layout (de)compressors use, they must be consistent:
/// a point is between 1 and `u16::MAX` bytes (decompressors allocate memory according
/// to the size of the items), and each item has the size of its type.
#[test]
fn test_laz_vlr_invalid_items() {
    use crate::laszip::{LazItemRecordBuilder, LazItemType, LazVlr};
    use crate::LasZipError;

    let read_back = |items| {
        let mut data = Vec::<u8>::new();
        LazVlr::from_laz_items(items).write_to(&mut data).unwrap();
        LazVlr::read_from(data.as_slice())
    };

    let items = LazItemRecordBuilder::new()
        .add_item(LazItemType::Byte(40_000))
        .add_item(LazItemType::Byte(40_000))
        .build();
    let result = read_back(items);
    assert!(
        matches!(result, Err(LasZipError::InvalidPointSize(80_000))),
        "{result:?}"
    );

    // The number of items (u16) is at offset 32, patch it to 0
    let mut data = Vec::<u8>::new();
    let items = LazItemRecordBuilder::default_for_point_format_id(0, 0).unwrap();
    LazVlr::from_laz_items(items).write_to(&mut data).unwrap();
    data.truncate(34);
    data[32..34].copy_from_slice(&0u16.to_le_bytes());
    let result = LazVlr::read_from(data.as_slice());
    assert!(
        matches!(result, Err(LasZipError::InvalidPointSize(0))),
        "{result:?}"
    );

    // Point10 is 20 bytes
    let mut items = LazItemRecordBuilder::new()
        .add_item(LazItemType::Point10)
        .build();
    items[0].size = 21;
    let result = read_back(items);
    assert!(
        matches!(
            result,
            Err(LasZipError::InvalidLazItemSize(LazItemType::Point10, 21))
        ),
        "{result:?}"
    );
}

/// The chunk size comes from the vlr, which comes from the data.
#[cfg(feature = "parallel")]
#[test]
fn test_par_huge_chunk_size() {
    use crate::laszip::LazVlrBuilder;
    use crate::{LasZipCompressor, LasZipError, ParLasZipCompressor, ParLasZipDecompressor};

    fn is_out_of_memory<T>(result: crate::Result<T>) -> bool {
        matches!(result, Err(LasZipError::IoError(e)) if e.kind() == std::io::ErrorKind::OutOfMemory)
    }

    let vlr = LazVlrBuilder::default()
        .with_point_format(0, 0)
        .unwrap()
        .build();
    let point_size = vlr.items_size() as usize;
    let points = test_points(10, point_size);
    let mut compressor = LasZipCompressor::new(Cursor::new(Vec::<u8>::new()), vlr).unwrap();
    compressor.compress_many(&points).unwrap();
    compressor.done().unwrap();
    let data = compressor.into_inner().into_inner();

    let hostile_vlr = LazVlrBuilder::default()
        .with_point_format(0, 0)
        .unwrap()
        .with_fixed_chunk_size(u32::MAX - 1)
        .build();

    let result = ParLasZipCompressor::new(Cursor::new(Vec::<u8>::new()), hostile_vlr.clone());
    assert!(is_out_of_memory(result));

    // The decompressor only decompresses the points requested, not the whole chunk
    let mut decompressed = vec![0u8; points.len()];
    let mut decompressor =
        ParLasZipDecompressor::new(Cursor::new(data.clone()), hostile_vlr.clone()).unwrap();
    for point in decompressed.chunks_exact_mut(point_size) {
        decompressor.decompress_many(point).unwrap();
    }
    assert!(decompressed == points);

    let mut point = vec![0u8; point_size];
    let mut decompressor = ParLasZipDecompressor::new(Cursor::new(data), hostile_vlr).unwrap();
    decompressor.seek(5).unwrap();
    decompressor.decompress_many(&mut point).unwrap();
    assert!(point == points[5 * point_size..6 * point_size]);
}

/// Returns the vlr (fixed-size chunks of 100 points), the points,
/// and the compressed data (offset to the chunk table, chunks, chunk table)
#[cfg(feature = "parallel")]
fn par_test_data(num_points: usize) -> (crate::LazVlr, Vec<u8>, Vec<u8>) {
    use crate::laszip::LazVlrBuilder;

    let vlr = LazVlrBuilder::default()
        .with_point_format(0, 0)
        .unwrap()
        .with_fixed_chunk_size(100)
        .build();
    let points = (0..num_points * vlr.items_size() as usize)
        .map(|i| (i * 7 % 251) as u8)
        .collect::<Vec<u8>>();
    let mut compressed = Cursor::new(Vec::<u8>::new());
    crate::par_compress_buffer(&mut compressed, &points, &vlr).unwrap();
    (vlr, points, compressed.into_inner())
}

#[cfg(feature = "parallel")]
#[test]
fn test_par_decompress_buffer() {
    // 250 points: the last chunk is not full
    for num_points in [200, 250] {
        let (vlr, points, compressed) = par_test_data(num_points);
        let mut decompressed = vec![0u8; points.len()];
        crate::par_decompress_buffer(&compressed, &mut decompressed, &vlr).unwrap();
        assert!(decompressed == points);

        // As many points as the output can hold are decompressed
        let mut decompressed = vec![0u8; 150 * vlr.items_size() as usize];
        crate::par_decompress_buffer(&compressed, &mut decompressed, &vlr).unwrap();
        assert!(decompressed == points[..decompressed.len()]);
    }
}

/// The chunk table comes from the data, its counts must be checked against the buffers.
#[cfg(feature = "parallel")]
#[test]
fn test_par_decompress_chunk_table_bigger_than_data() {
    use crate::laszip::{ChunkTable, ChunkTableEntry};
    use crate::LasZipError;

    fn is_unexpected_eof(result: crate::Result<()>) -> bool {
        matches!(result, Err(LasZipError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof)
    }

    let (vlr, points, compressed) = par_test_data(250);
    let mut decompressed = vec![0u8; points.len()];

    // Rewrite the chunk table, with a chunk bigger than the data
    let chunk_table = ChunkTable::read_from(Cursor::new(&compressed), &vlr).unwrap();
    let offset = i64::from_le_bytes(compressed[..8].try_into().unwrap()) as usize;
    let mut hostile_table = ChunkTable::default();
    for (i, entry) in chunk_table.as_ref().iter().enumerate() {
        let byte_count = if i == 1 { 1 << 30 } else { entry.byte_count };
        hostile_table.push(ChunkTableEntry {
            byte_count,
            ..*entry
        });
    }
    let mut hostile = compressed[..offset].to_vec();
    hostile_table.write_to(&mut hostile, &vlr).unwrap();
    let result = crate::par_decompress_buffer(&hostile, &mut decompressed, &vlr);
    assert!(is_unexpected_eof(result));

    // Chunk table given directly, with counts that overflow
    let hostile_table = [ChunkTableEntry {
        point_count: u64::MAX,
        byte_count: u64::MAX,
    }];
    let result = crate::par_decompress(&compressed[8..], &mut decompressed, &vlr, &hostile_table);
    assert!(is_unexpected_eof(result));
}

/// Points whose bytes change from one point to the next
fn test_points(num_points: usize, point_size: usize) -> Vec<u8> {
    (0..num_points * point_size)
        .map(|i| (i * 7 % 251) as u8)
        .collect()
}

/// Returns the vlr, the points, and the points compressed in chunks of `chunk_sizes` points
fn compress_in_variable_chunks(
    point_format: u8,
    chunk_sizes: &[usize],
) -> (crate::LazVlr, Vec<u8>, Vec<u8>) {
    use crate::laszip::{LazItemRecordBuilder, LazVlrBuilder};
    use crate::LasZipCompressor;

    let items = LazItemRecordBuilder::default_for_point_format_id(point_format, 0).unwrap();
    let vlr = LazVlrBuilder::new(items).with_variable_chunk_size().build();
    let point_size = vlr.items_size() as usize;
    let points = test_points(chunk_sizes.iter().sum(), point_size);
    let mut rest = points.as_slice();
    let chunks = chunk_sizes.iter().map(|n| {
        let (chunk, tail) = rest.split_at(n * point_size);
        rest = tail;
        chunk
    });
    let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
    compressor.compress_chunks(chunks).unwrap();
    compressor.done().unwrap();
    (vlr, points, compressor.into_inner().into_inner())
}

/// A chunk without points must not be added to the chunk table
#[test]
fn test_no_empty_chunk_in_chunk_table() {
    use crate::laszip::{ChunkTable, LazItemRecordBuilder, LazVlrBuilder};
    use crate::LasZipCompressor;

    let point_counts = |vlr: &crate::LazVlr, data: &[u8]| {
        let chunk_table = ChunkTable::read_from(Cursor::new(data), vlr).unwrap();
        chunk_table
            .as_ref()
            .iter()
            .map(|entry| entry.point_count)
            .collect::<Vec<_>>()
    };

    for point_format in [0, 6] {
        // compress_chunks finishes each chunk
        let (vlr, _, data) = compress_in_variable_chunks(point_format, &[30, 50, 20]);
        assert_eq!(point_counts(&vlr, &data), [30, 50, 20]);

        // No points at all
        for vlr in [
            vlr.clone(),
            LazVlrBuilder::new(
                LazItemRecordBuilder::default_for_point_format_id(point_format, 0).unwrap(),
            )
            .build(),
        ] {
            let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
            compressor.done().unwrap();
            let data = compressor.into_inner().into_inner();
            assert!(point_counts(&vlr, &data).is_empty());
        }
    }
}

/// Layered (de)compressors have one context per scanner channel,
/// created when the channel is first used.
#[test]
fn test_scanner_channel_switches_roundtrip() {
    use crate::laszip::{LazItemRecordBuilder, LazVlr};
    use crate::{LasZipCompressor, LasZipDecompressor};

    for items in [
        LazItemRecordBuilder::version_3_of::<crate::las::Point10>(3),
        LazItemRecordBuilder::version_4_of::<crate::las::Point10>(3),
    ] {
        let vlr = LazVlr::from_laz_items(items);
        let point_size = vlr.items_size() as usize;
        let mut points = test_points(200, point_size);
        // Channels: 0, 2, 0, 3, 1, 2... (bits 4 and 5 of the 16th byte)
        for (i, point) in points.chunks_exact_mut(point_size).enumerate() {
            let channel = [0u8, 2, 0, 3, 1, 2][(i / 7) % 6];
            point[15] = (point[15] & !0b0011_0000) | (channel << 4);
        }

        let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
        compressor.compress_many(&points).unwrap();
        compressor.done().unwrap();
        let compressed = Cursor::new(compressor.into_inner().into_inner());

        let mut decompressed = vec![0u8; points.len()];
        let mut decompressor = LasZipDecompressor::new(compressed, vlr).unwrap();
        decompressor.decompress_many(&mut decompressed).unwrap();
        assert!(decompressed == points);
    }
}

/// On a valid stream, a 16 bits symbol is always below 2^16,
/// with corrupted data it may not, which must not be silently truncated.
#[test]
fn test_decoder_symbol_does_not_fit() {
    use crate::decoders::ArithmeticDecoder;

    // read_bits(32) starts by reading a 16 bits symbol, which is
    // value / (length >> 16) = 0xFFFF0000 / 0xFFFF = 2^16
    let mut decoder = ArithmeticDecoder::new(Cursor::new(vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0]));
    decoder.read_init_bytes().unwrap();
    let error = decoder.read_bits(32).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

/// Differences between values must wrap around (like in LASzip),
/// instead of overflowing.
#[test]
fn test_wrapping_values_roundtrip() {
    use crate::laszip::{LazItemRecordBuilder, LazVlr};
    use crate::{LasZipCompressor, LasZipDecompressor};

    fn roundtrip(items: Vec<crate::laszip::LazItem>, points: &[u8]) {
        let vlr = LazVlr::from_laz_items(items);
        let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
        compressor.compress_many(points).unwrap();
        compressor.done().unwrap();
        let compressed = Cursor::new(compressor.into_inner().into_inner());

        let mut decompressed = vec![0u8; points.len()];
        let mut decompressor = LasZipDecompressor::new(compressed, vlr).unwrap();
        decompressor.decompress_many(&mut decompressed).unwrap();
        assert!(decompressed == points);
    }

    // Point10 version 1: x and y jump between the extremes
    let items = LazItemRecordBuilder::version_1_of::<crate::las::Point0>(0);
    let mut points = vec![0u8; 3 * 20];
    for (point, (x, y)) in points.chunks_exact_mut(20).zip([
        (i32::MIN, i32::MAX),
        (i32::MAX, i32::MIN),
        (i32::MIN, i32::MAX),
    ]) {
        point[0..4].copy_from_slice(&x.to_le_bytes());
        point[4..8].copy_from_slice(&y.to_le_bytes());
    }
    roundtrip(items, &points);

    // Wavepacket offset (u64) and size (u32), in point format 4 and 9 (v3)
    let offsets_and_sizes = [(1u64, 1u32), (1 << 63, 1), (u64::MAX, 1), (0, 1)];
    for (point_format, wavepacket_start) in [(4u8, 28usize), (9, 30)] {
        let items = LazItemRecordBuilder::default_for_point_format_id(point_format, 0).unwrap();
        let point_size = items.iter().map(|item| item.size() as usize).sum::<usize>();
        let mut points = vec![0u8; offsets_and_sizes.len() * point_size];
        for (point, (offset, size)) in points.chunks_exact_mut(point_size).zip(offsets_and_sizes) {
            let wavepacket = &mut point[wavepacket_start..];
            wavepacket[1..9].copy_from_slice(&offset.to_le_bytes());
            wavepacket[9..13].copy_from_slice(&size.to_le_bytes());
        }
        roundtrip(items, &points);
    }
}

/// Counts are u32 in the chunk table, they must not be read as negative i32
#[test]
fn test_chunk_table_counts_above_i32_max() {
    use crate::laszip::{ChunkTable, ChunkTableEntry};

    let mut chunk_table = ChunkTable::default();
    chunk_table.push(ChunkTableEntry {
        point_count: 10,
        byte_count: 3_000_000_000,
    });
    chunk_table.push(ChunkTableEntry {
        point_count: 3_000_000_000,
        byte_count: 20,
    });
    let mut data = Cursor::new(Vec::<u8>::new());
    chunk_table.write(&mut data, true).unwrap();
    data.set_position(0);

    let read = ChunkTable::read(&mut data, true).unwrap();
    let counts = |table: &ChunkTable| {
        table
            .as_ref()
            .iter()
            .map(|entry| (entry.point_count, entry.byte_count))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&read), counts(&chunk_table));
}

/// With variable-size chunks, the position of a point in its chunk
/// is not `index % chunk_size`.
#[test]
fn test_seek_variable_size_chunks() {
    use crate::LasZipDecompressor;

    for point_format in [0, 6] {
        let (vlr, points, data) = compress_in_variable_chunks(point_format, &[30, 50, 20]);
        let point_size = vlr.items_size() as usize;
        let mut point = vec![0u8; point_size];
        for index in [0usize, 29, 30, 45, 80, 99] {
            let expected = &points[index * point_size..(index + 1) * point_size];

            let mut decompressor =
                LasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
            decompressor.seek(index as u64).unwrap();
            decompressor.decompress_one(&mut point).unwrap();
            assert_eq!(
                point, expected,
                "point format {point_format}, index {index}"
            );

            #[cfg(feature = "parallel")]
            {
                let mut decompressor =
                    crate::ParLasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
                decompressor.seek(index as u64).unwrap();
                decompressor.decompress_many(&mut point).unwrap();
                assert_eq!(
                    point, expected,
                    "point format {point_format}, index {index}"
                );
            }
        }
    }
}

/// The chunk table may describe fewer chunks than there are, or fewer points than requested.
#[test]
fn test_decompress_more_points_than_chunk_table() {
    use crate::laszip::ChunkTable;
    use crate::LasZipDecompressor;

    for point_format in [0, 6] {
        let (vlr, points, data) = compress_in_variable_chunks(point_format, &[30, 50, 20]);

        // Rewrite the chunk table with only the first 2 chunks
        let chunk_table = ChunkTable::read_from(Cursor::new(&data), &vlr).unwrap();
        let offset = i64::from_le_bytes(data[..8].try_into().unwrap()) as usize;
        let mut short_table = ChunkTable::default();
        short_table.push(chunk_table[0]);
        short_table.push(chunk_table[1]);
        let mut data = data[..offset].to_vec();
        short_table.write_to(&mut data, &vlr).unwrap();

        let mut decompressed = vec![0u8; points.len()];
        let mut decompressor = LasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
        let result = decompressor.decompress_many(&mut decompressed);
        assert!(result.is_err(), "point format {point_format}");

        #[cfg(feature = "parallel")]
        {
            let mut decompressor =
                crate::ParLasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
            let result = decompressor.decompress_many(&mut decompressed);
            assert!(result.is_err(), "point format {point_format}");
        }
    }
}

/// Appending to a file said to have no points overwrites all its chunks.
#[test]
fn test_append_to_zero_points() {
    use crate::laszip::{LazItemRecordBuilder, LazVlrBuilder};
    use crate::{LasZipAppender, LasZipCompressor, LasZipDecompressor};

    let items = LazItemRecordBuilder::default_for_point_format_id(0, 0).unwrap();
    let vlr = LazVlrBuilder::new(items).with_fixed_chunk_size(100).build();
    let point_size = vlr.items_size() as usize;
    let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
    compressor
        .compress_many(&test_points(250, point_size))
        .unwrap();
    compressor.done().unwrap();
    let data = compressor.into_inner().into_inner();
    let new_points = test_points(10, point_size)
        .iter()
        .map(|b| b.wrapping_add(1))
        .collect::<Vec<u8>>();

    let check = |data: Vec<u8>| {
        let mut decompressed = vec![0u8; new_points.len()];
        let mut decompressor = LasZipDecompressor::new(Cursor::new(data), vlr.clone()).unwrap();
        decompressor.decompress_many(&mut decompressed).unwrap();
        assert!(decompressed == new_points);
    };

    let mut appender = LasZipAppender::new(Cursor::new(data.clone()), vlr.clone(), 0).unwrap();
    appender.compress_many(&new_points).unwrap();
    appender.done().unwrap();
    check(appender.into_inner().into_inner());

    #[cfg(feature = "parallel")]
    {
        let mut appender =
            crate::ParLasZipAppender::new(Cursor::new(data), vlr.clone(), 0).unwrap();
        appender.compress_many(&new_points).unwrap();
        appender.done().unwrap();
        check(appender.into_inner().into_inner());
    }
}

/// The parallel compressor cannot use `compress_many` with variable-size chunks,
/// so the kept points of the last chunk must be compressed as a chunk.
#[cfg(feature = "parallel")]
#[test]
fn test_par_append_variable_size_chunks() {
    use crate::{LasZipDecompressor, ParLasZipAppender};

    for point_format in [0, 6] {
        let (vlr, points, data) = compress_in_variable_chunks(point_format, &[30, 50, 20]);
        let point_size = vlr.items_size() as usize;
        let new_points = test_points(10, point_size)
            .iter()
            .map(|b| b.wrapping_add(1))
            .collect::<Vec<u8>>();

        let mut appender = ParLasZipAppender::new(Cursor::new(data), vlr.clone(), 100).unwrap();
        appender.compress_chunks([new_points.as_slice()]).unwrap();
        appender.done().unwrap();

        let mut decompressed = vec![0u8; points.len() + new_points.len()];
        let mut decompressor =
            LasZipDecompressor::new(Cursor::new(appender.into_inner().into_inner()), vlr).unwrap();
        decompressor.decompress_many(&mut decompressed).unwrap();
        assert!(decompressed[..points.len()] == points);
        assert!(decompressed[points.len()..] == new_points);
    }
}

/// A buffer smaller than a point is an error.
#[test]
fn test_buffer_smaller_than_point() {
    use crate::{LasZipCompressor, LasZipDecompressor};

    let (vlr, _, data) = compress_in_variable_chunks(0, &[30]);
    let mut point = vec![0u8; vlr.items_size() as usize - 1];

    let mut decompressor = LasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
    let error = decompressor.decompress_one(&mut point).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);

    let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr).unwrap();
    let error = compressor.compress_one(&point).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}

/// PointWise compression has only one chunk, even if the vlr says chunks have a variable size.
#[test]
fn test_point_wise_ignores_chunk_size() {
    use crate::las::file::{read_header_and_vlrs, SimpleReader};
    use crate::laszip::LazVlr;
    use crate::LasZipDecompressor;

    let mut las_reader =
        SimpleReader::new(File::open("tests/data/point-version-1-point-wise.las").unwrap())
            .unwrap();
    let mut expected = vec![];
    las_reader.read_to_end(&mut expected).unwrap();

    let mut laz_file = File::open("tests/data/point-version-1-point-wise.laz").unwrap();
    let (_, vlr) = read_header_and_vlrs(&mut laz_file).unwrap();
    // A chunk size of 0 on disk means variable-size chunks
    let mut vlr_data = vec![];
    vlr.unwrap().write_to(&mut vlr_data).unwrap();
    vlr_data[12..16].copy_from_slice(&0u32.to_le_bytes());
    let vlr = LazVlr::read_from(vlr_data.as_slice()).unwrap();
    assert!(vlr.uses_variable_size_chunks());

    let mut decompressed = vec![0u8; expected.len()];
    let mut decompressor = LasZipDecompressor::new(laz_file, vlr).unwrap();
    decompressor.decompress_many(&mut decompressed).unwrap();
    assert!(decompressed == expected);
}

/// The parallel decompressor keeps the last chunk it read, to decompress its other points
/// on the next calls.
#[cfg(feature = "parallel")]
#[test]
fn test_par_decompress_many_irregular_sizes() {
    use crate::ParLasZipDecompressor;

    let fixed = par_test_data(250);
    let variable = compress_in_variable_chunks(6, &[30, 50, 20, 1, 99]);
    for (vlr, points, data) in [fixed, variable] {
        let point_size = vlr.items_size() as usize;
        let num_points = points.len() / point_size;

        let mut decompressor = ParLasZipDecompressor::new(Cursor::new(&data), vlr.clone()).unwrap();
        let mut decompressed = vec![0u8; points.len()];
        let mut start = 0;
        for num in [1, 7, 64, 3, 100, 29].into_iter().cycle() {
            let end = (start + num).min(num_points);
            decompressor
                .decompress_many(&mut decompressed[start * point_size..end * point_size])
                .unwrap();
            start = end;
            if start == num_points {
                break;
            }
        }
        assert!(decompressed == points);
        let mut point = vec![0u8; point_size];
        assert!(decompressor.decompress_many(&mut point).is_err());

        // Seek, then read across chunks
        let mut decompressor = ParLasZipDecompressor::new(Cursor::new(&data), vlr).unwrap();
        decompressor.seek(95).unwrap();
        let mut decompressed = vec![0u8; 100 * point_size];
        decompressor.decompress_many(&mut decompressed).unwrap();
        assert!(decompressed == points[95 * point_size..195 * point_size]);
    }
}
