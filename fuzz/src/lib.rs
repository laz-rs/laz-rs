//! Things shared by the fuzz targets.
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Cursor, Seek, SeekFrom};
use std::sync::OnceLock;

use laz::las::file::{read_vlrs_and_get_laszip_vlr, QuickHeader};
use laz::las::{Point0, Point1, Point2, Point3, Point4, Point5};
use laz::las::{Point10, Point6, Point7, Point8, Point9};
use laz::laszip::{LazItem, LazItemRecordBuilder, LazItemType, LazVlrBuilder};
use laz::LasZipCompressor;
use libfuzzer_sys::arbitrary::{self, Arbitrary};

/// Allocations bigger than this fail (instead of reaching libFuzzer's malloc limit),
/// so that fallible allocations return an error, while infallible ones abort, which is a crash.
const MAX_ALLOCATION: usize = 256 << 20;

pub struct LimitedAllocator;

unsafe impl GlobalAlloc for LimitedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MAX_ALLOCATION {
            std::ptr::null_mut()
        } else {
            System.alloc(layout)
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() > MAX_ALLOCATION {
            std::ptr::null_mut()
        } else {
            System.alloc_zeroed(layout)
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > MAX_ALLOCATION {
            std::ptr::null_mut()
        } else {
            System.realloc(ptr, layout, new_size)
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: LimitedAllocator = LimitedAllocator;

/// A valid LAZ data, the fuzzer corrupts it.
pub struct Seed {
    /// The record data of the Laszip vlr
    pub vlr: Vec<u8>,
    /// The point data (offset to the chunk table, chunks, chunk table)
    pub data: Vec<u8>,
}

/// Modification of a [Seed]
#[derive(Debug, Arbitrary)]
pub enum Patch {
    VlrByte {
        position: u16,
        value: u8,
    },
    VlrU32 {
        position: u16,
        value: u32,
    },
    VlrTruncate(u16),
    VlrPush(u8),
    DataByte {
        position: u32,
        value: u8,
    },
    DataU32 {
        position: u32,
        value: u32,
    },
    /// The chunk table is at the end of the data
    DataByteFromEnd {
        position: u16,
        value: u8,
    },
    DataTruncate(u32),
}

fn write_u32(buf: &mut [u8], position: usize, value: u32) {
    if buf.len() >= 4 {
        let position = position % (buf.len() - 3);
        buf[position..position + 4].copy_from_slice(&value.to_le_bytes());
    }
}

impl Seed {
    /// Returns the vlr and data of the seed, modified by the patches
    pub fn patched(&self, patches: &[Patch]) -> (Vec<u8>, Vec<u8>) {
        let mut vlr = self.vlr.clone();
        let mut data = self.data.clone();
        for patch in patches {
            match *patch {
                Patch::VlrByte { position, value } if !vlr.is_empty() => {
                    let len = vlr.len();
                    vlr[usize::from(position) % len] = value;
                }
                Patch::VlrU32 { position, value } => write_u32(&mut vlr, position.into(), value),
                Patch::VlrTruncate(len) => vlr.truncate(len.into()),
                Patch::VlrPush(value) => vlr.push(value),
                Patch::DataByte { position, value } if !data.is_empty() => {
                    let len = data.len();
                    data[position as usize % len] = value;
                }
                Patch::DataU32 { position, value } => {
                    write_u32(&mut data, position as usize, value)
                }
                Patch::DataByteFromEnd { position, value } if !data.is_empty() => {
                    let len = data.len();
                    data[len - 1 - usize::from(position) % len] = value;
                }
                Patch::DataTruncate(len) => data.truncate(len as usize),
                _ => {}
            }
        }
        (vlr, data)
    }
}

const TEST_FILES: [&[u8]; 6] = [
    include_bytes!("../../tests/data/extra-bytes.laz"),
    include_bytes!("../../tests/data/point10.laz"),
    include_bytes!("../../tests/data/point-color.laz"),
    include_bytes!("../../tests/data/point-time-color.laz"),
    include_bytes!("../../tests/data/point-time.laz"),
    include_bytes!("../../tests/data/point-version-1-point-wise.laz"),
];

fn seed_from_file(file: &[u8]) -> Seed {
    let mut cursor = Cursor::new(file);
    let header = QuickHeader::read_from(&mut cursor).unwrap();
    cursor
        .seek(SeekFrom::Start(header.header_size.into()))
        .unwrap();
    let vlr = read_vlrs_and_get_laszip_vlr(&mut cursor, &header)
        .unwrap()
        .unwrap();
    let mut vlr_data = vec![];
    vlr.write_to(&mut vlr_data).unwrap();
    let start = header.offset_to_points as usize;
    let mut data = file[start..].to_vec();
    // The offset to the chunk table is from the start of the file,
    // make it from the start of the data. (PointWise, compressor 1, has no chunk table)
    let compressor = u16::from_le_bytes([vlr_data[0], vlr_data[1]]);
    if compressor != 1 {
        let offset = i64::from_le_bytes(data[..8].try_into().unwrap());
        data[..8].copy_from_slice(&(offset - start as i64).to_le_bytes());
    }
    Seed {
        vlr: vlr_data,
        data,
    }
}

/// Compresses deterministic, somewhat compressible, points
fn generated_seed(items: Vec<LazItem>, variable_size_chunks: bool) -> Seed {
    let builder = LazVlrBuilder::new(items);
    let vlr = if variable_size_chunks {
        builder.with_variable_chunk_size().build()
    } else {
        builder.with_fixed_chunk_size(200).build()
    };
    let point_size = vlr.items_size() as usize;
    let num_points = 500;
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut points = vec![0u8; num_points * point_size];
    for i in 0..points.len() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        points[i] = if i < point_size || state % 4 == 0 {
            state as u8
        } else {
            points[i - point_size]
        };
    }
    let mut compressor = LasZipCompressor::new(Cursor::new(vec![]), vlr.clone()).unwrap();
    if variable_size_chunks {
        let (first, rest) = points.split_at(150 * point_size);
        compressor.compress_chunks([first, rest]).unwrap();
    } else {
        compressor.compress_many(&points).unwrap();
    }
    compressor.done().unwrap();
    let mut vlr_data = vec![];
    vlr.write_to(&mut vlr_data).unwrap();
    Seed {
        vlr: vlr_data,
        data: compressor.into_inner().into_inner(),
    }
}

/// The test files (point formats 0 to 3) and generated data for the others
pub fn seeds() -> &'static [Seed] {
    static SEEDS: OnceLock<Vec<Seed>> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let mut seeds = TEST_FILES
            .map(seed_from_file)
            .into_iter()
            .collect::<Vec<_>>();
        for (point_format, num_extra_bytes, variable_size_chunks) in [
            (0, 0, true),
            (5, 0, false),
            (6, 0, false),
            (6, 0, true),
            (7, 3, false),
            (8, 0, true),
            (10, 2, false),
        ] {
            let items =
                LazItemRecordBuilder::default_for_point_format_id(point_format, num_extra_bytes)
                    .unwrap();
            seeds.push(generated_seed(items, variable_size_chunks));
        }
        seeds.push(generated_seed(
            LazItemRecordBuilder::version_4_of::<Point7>(2),
            false,
        ));
        seeds.push(generated_seed(
            LazItemRecordBuilder::version_4_of::<Point8>(0),
            true,
        ));
        seeds
    })
}

/// The items (point format and compression version) the roundtrip target uses
pub fn item_records() -> &'static [Vec<LazItem>] {
    static ITEMS: OnceLock<Vec<Vec<LazItem>>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        let mut records = vec![];
        for num_extra_bytes in [0, 5] {
            records.extend([
                LazItemRecordBuilder::version_1_of::<Point0>(num_extra_bytes),
                LazItemRecordBuilder::version_1_of::<Point1>(num_extra_bytes),
                LazItemRecordBuilder::version_1_of::<Point2>(num_extra_bytes),
                LazItemRecordBuilder::version_1_of::<Point3>(num_extra_bytes),
                LazItemRecordBuilder::version_1_of::<Point4>(num_extra_bytes),
                LazItemRecordBuilder::version_1_of::<Point5>(num_extra_bytes),
                LazItemRecordBuilder::version_4_of::<Point6>(num_extra_bytes),
                LazItemRecordBuilder::version_4_of::<Point7>(num_extra_bytes),
                LazItemRecordBuilder::version_4_of::<Point8>(num_extra_bytes),
                LazItemRecordBuilder::version_4_of::<Point9>(num_extra_bytes),
                LazItemRecordBuilder::version_4_of::<Point10>(num_extra_bytes),
            ]);
            for point_format in 0..=10 {
                records.push(
                    LazItemRecordBuilder::default_for_point_format_id(
                        point_format,
                        num_extra_bytes,
                    )
                    .unwrap(),
                );
            }
        }
        records
    })
}

/// Like LASzip, the wavepacket compression is lossy for packet sizes >= 2^31,
/// so the roundtrip target clears the top bit of the packet sizes.
pub fn make_wavepackets_lossless(items: &[LazItem], points: &mut [u8], point_size: usize) {
    let mut item_start = 0;
    for item in items {
        if matches!(
            item.item_type(),
            LazItemType::WavePacket13 | LazItemType::WavePacket14
        ) {
            // descriptor index (u8), offset (u64), size (u32)...
            let top_byte_of_size = item_start + 1 + 8 + 3;
            for point in points.chunks_exact_mut(point_size) {
                point[top_byte_of_size] &= 0x7F;
            }
        }
        item_start += usize::from(item.size());
    }
}
