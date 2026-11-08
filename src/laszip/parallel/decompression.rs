use std::io::{Cursor, Read, Seek, SeekFrom};

use rayon::prelude::*;

use crate::buffer::read_exact_into_vec;
use crate::las::selective::DecompressionSelection;
use crate::laszip::chunk_table::{ChunkTable, ChunkTableEntry};
use crate::laszip::details::record_decompressor_from_laz_items;
use crate::laszip::CompressorType;
use crate::record::RecordDecompressor;
use crate::{LasZipError, LazVlr};

/// A chunk whose decompression started, but which still has points to decompress.
///
/// Its points are decompressed only when requested: the point count of a chunk
/// comes from the data, decompressing them all upfront could take a lot of time and memory.
struct PartialChunk {
    decompressor: Box<dyn RecordDecompressor<Cursor<Vec<u8>>> + Send + Sync>,
    num_points_left: u64,
}

impl PartialChunk {
    /// Decompresses the next points of the chunk, `out` must not hold more than the points left
    fn decompress(&mut self, out: &mut [u8]) -> std::io::Result<()> {
        self.decompressor.decompress_many(out)?;
        self.num_points_left -= (out.len() / self.decompressor.record_size()) as u64;
        Ok(())
    }
}

/// Laszip decompressor, that can decompress data using multiple threads
///
/// Supports both fixed-size and variable-size chunks.
pub struct ParLasZipDecompressor<R> {
    vlr: LazVlr,
    /// Table of chunks read from the source.
    chunk_table: ChunkTable,
    last_chunk_read: isize,
    /// Position of the first compressed point.
    start_of_data: u64,
    /// The last chunk read, if not all its points were decompressed
    current_chunk: Option<PartialChunk>,
    // `internal_buffer` is used to hold the chunks to be decompressed
    // after copying them from the source.
    // Each thread will receive a chunk of this buffer to decompress it.
    // It makes the decompression io-free, which means no performance penalty.
    // And it is ok to have such an internal buffer as
    // the compressed data is much, much smaller that uncompressed data.
    internal_buffer: Vec<u8>,
    source: R,
    // Contains which fields the user wants to decompress or not
    selection: DecompressionSelection,
}

impl<R: Read + Seek> ParLasZipDecompressor<R> {
    /// Creates a new decompressor
    ///
    /// Fails if no chunk table could be found.
    ///
    /// The created decompressor will decompress all data
    pub fn new(source: R, vlr: LazVlr) -> crate::Result<Self> {
        Self::selective(source, vlr, DecompressionSelection::all())
    }

    /// Creates a new decompressor, that will only decompress
    /// fields that are selected by the `selection`.
    ///
    /// Fails if not chunk table could be found
    pub fn selective(
        mut source: R,
        vlr: LazVlr,
        selection: DecompressionSelection,
    ) -> crate::Result<Self> {
        // Technically we could support PointWise compressor
        // But it's old and rare so not much point to do so
        if vlr.compressor != CompressorType::PointWiseChunked
            && vlr.compressor != CompressorType::LayeredChunked
        {
            return Err(LasZipError::UnsupportedCompressorType(vlr.compressor));
        }
        let chunk_table = ChunkTable::read_from(&mut source, &vlr)?;
        let start_of_data = source.seek(SeekFrom::Current(0))?;

        Ok(Self {
            source,
            vlr,
            chunk_table,
            current_chunk: None,
            internal_buffer: vec![],
            last_chunk_read: -1,
            start_of_data,
            selection,
        })
    }

    /// Decompresses many points using multiple threads
    ///
    /// For this function to actually use multiple threads, the `points`
    /// buffer shall hold more points that the vlr's `chunk_size`.
    pub fn decompress_many(&mut self, out: &mut [u8]) -> crate::Result<()> {
        let point_size = self.vlr.items_size() as usize;
        assert_eq!(out.len() % point_size, 0);

        // 1. The first points are the ones left in the current chunk
        let mut current_chunk = self.current_chunk.take();
        let num_points_from_current_chunk = current_chunk.as_ref().map_or(0, |chunk| {
            chunk.num_points_left.min((out.len() / point_size) as u64)
        }) as usize;
        let (out_current_chunk, out_decompress) =
            out.split_at_mut(num_points_from_current_chunk * point_size);

        if out_decompress.is_empty() {
            if let Some(chunk) = current_chunk.as_mut() {
                chunk.decompress(out_current_chunk)?;
            }
            self.current_chunk = current_chunk.filter(|chunk| chunk.num_points_left > 0);
            return Ok(());
        }

        // 2. Find out how many chunks we have to decompress
        // and load their compressed bytes in our internal buffer
        let num_requested_points_left = (out_decompress.len() / point_size) as u64;
        let start_index = (self.last_chunk_read + 1) as usize;
        let mut num_points = 0u64;
        let mut num_chunks_to_decompress = 0;
        let mut num_bytes_to_read = 0u64;
        for entry in &self.chunk_table[start_index..] {
            num_points += entry.point_count;
            num_chunks_to_decompress += 1;
            num_bytes_to_read += entry.byte_count;
            if num_points >= num_requested_points_left {
                break;
            }
        }
        let end_index = start_index + num_chunks_to_decompress;

        if num_points < num_requested_points_left {
            return Err(LasZipError::IoError(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "not enough points in the chunk table",
            )));
        }
        debug_assert!(num_chunks_to_decompress >= 1);

        // Read the necessary compressed bytes into our internal buffer
        read_exact_into_vec(
            &mut self.source,
            &mut self.internal_buffer,
            usize::try_from(num_bytes_to_read)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::OutOfMemory))?,
        )?;

        // 3. Decompress, in parallel:
        // - the points left in the current chunk,
        // - the `n - 1` first chunks
        // - the `n` chunk, but only the points requested, it becomes the current chunk.
        //
        // We start by splitting all the buffers in two, one for the so called `n-1` chunks
        // and one for the `n` chunk.
        let head_chunks_table = &self.chunk_table[start_index..end_index - 1];
        let tail_chunk_entry = self.chunk_table[end_index - 1];
        // The sums fit in a usize as the bytes were read in memory, and the points are fewer
        // than the requested ones (which fit in the output)
        let num_bytes_in_head_chunks = (num_bytes_to_read - tail_chunk_entry.byte_count) as usize;
        let num_points_in_head_chunks = (num_points - tail_chunk_entry.point_count) as usize;
        let (head_chunks, tail_chunk) = self.internal_buffer.split_at(num_bytes_in_head_chunks);
        let (head_output, tail_output) =
            out_decompress.split_at_mut(num_points_in_head_chunks * point_size);

        // These are to make the borrow checker happy, self is not `Send`.
        let vlr = &self.vlr;
        let selection = self.selection;

        let (current_chunk_result, (head_result, tail_result)) = rayon::join(
            || match current_chunk.as_mut() {
                Some(chunk) => chunk.decompress(out_current_chunk),
                None => Ok(()),
            },
            || {
                rayon::join(
                    || -> crate::Result<()> {
                        par_decompress_selective(
                            head_chunks,
                            head_output,
                            vlr,
                            head_chunks_table,
                            selection,
                        )
                    },
                    || -> crate::Result<Option<PartialChunk>> {
                        let mut chunk_bytes = Vec::new();
                        chunk_bytes
                            .try_reserve_exact(tail_chunk.len())
                            .map_err(std::io::Error::from)?;
                        chunk_bytes.extend_from_slice(tail_chunk);
                        let mut decompressor = record_decompressor_from_laz_items(
                            vlr.items(),
                            Cursor::new(chunk_bytes),
                        )?;
                        decompressor.set_selection(selection);
                        decompressor.decompress_many(tail_output)?;
                        // The output did not have more points than the chunk
                        let num_points_left =
                            tail_chunk_entry.point_count - (tail_output.len() / point_size) as u64;
                        Ok((num_points_left > 0).then_some(PartialChunk {
                            decompressor,
                            num_points_left,
                        }))
                    },
                )
            },
        );
        current_chunk_result?;
        head_result?;
        self.current_chunk = tail_result?;

        self.last_chunk_read += num_chunks_to_decompress as isize;
        Ok(())
    }

    /// Seeks to the position of the point at the given index
    pub fn seek(&mut self, index: u64) -> crate::Result<()> {
        self.current_chunk = None;

        let chunk_info = self.chunk_table.chunk_of_point(index);

        let (chunk_of_point, byte_offset, first_point) = match chunk_info {
            Some(v) => v,
            None => {
                let _ = self.source.seek(SeekFrom::End(0))?;
                return Ok(());
            }
        };

        let chunk_entry = self.chunk_table[chunk_of_point];
        let start_of_chunk_pos = self.start_of_data + byte_offset;
        self.source.seek(SeekFrom::Start(start_of_chunk_pos))?;
        let mut chunk_bytes = Vec::new();
        read_exact_into_vec(
            &mut self.source,
            &mut chunk_bytes,
            usize::try_from(chunk_entry.byte_count)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::OutOfMemory))?,
        )?;
        let mut decompressor =
            record_decompressor_from_laz_items(self.vlr.items(), Cursor::new(chunk_bytes))?;
        decompressor.set_selection(self.selection);
        self.last_chunk_read = chunk_of_point as isize;

        // Decompress (and discard) the points before the one we seek to
        let pos_in_chunk = index - first_point;
        let mut point = vec![0u8; decompressor.record_size()];
        for _ in 0..pos_in_chunk {
            if let Err(error) = decompressor.decompress_next(&mut point) {
                // With fixed-size chunks, the point count of the last chunk is not the real one,
                // so the point may not exist, in which case the next decompression fails.
                let is_last_chunk = chunk_of_point == self.chunk_table.len() - 1;
                if is_last_chunk && error.kind() == std::io::ErrorKind::UnexpectedEof {
                    return Ok(());
                }
                return Err(error.into());
            }
        }
        self.current_chunk = Some(PartialChunk {
            decompressor,
            num_points_left: chunk_entry.point_count - pos_in_chunk,
        });
        Ok(())
    }

    pub fn into_inner(self) -> R {
        self.source
    }

    pub fn get_mut(&mut self) -> &mut R {
        &mut self.source
    }

    pub fn get(&self) -> &R {
        &self.source
    }
}

impl<R: Read + Seek> crate::laszip::LazDecompressor for ParLasZipDecompressor<R> {
    fn decompress_one(&mut self, point: &mut [u8]) -> crate::Result<()> {
        self.decompress_many(point)
    }

    fn decompress_many(&mut self, points: &mut [u8]) -> crate::Result<()> {
        self.decompress_many(points)
    }

    fn seek(&mut self, index: u64) -> crate::Result<()> {
        self.seek(index)
    }
}

/// Decompresses all points from the buffer in parallel.
///
/// Each chunk is sent for decompression in a thread.
///
/// Just like [`decompress_buffer`] but the decompression is done using multiple threads
///
/// # Important
///
/// All the points in the doc of [`decompress_buffer`] applies to this
/// fn with the addition that  the chunk table _IS_ mandatory
///
/// [`decompress_buffer`]: fn.decompress_buffer.html
pub fn par_decompress_buffer(
    compressed_points_data: &[u8],
    decompressed_points: &mut [u8],
    laz_vlr: &LazVlr,
) -> crate::Result<()> {
    debug_assert_eq!(decompressed_points.len() % laz_vlr.items_size() as usize, 0);
    let mut cursor = std::io::Cursor::new(compressed_points_data);
    let chunk_table = ChunkTable::read_from(&mut cursor, &laz_vlr)?;

    let compressed_points = &compressed_points_data[ChunkTable::OFFSET_SIZE..];
    par_decompress(
        compressed_points,
        decompressed_points,
        laz_vlr,
        chunk_table.as_ref(),
    )
}

/// Actual the parallel decompression
///
/// `compressed_points` must contains only the bytes corresponding to the points
/// (so no offset, no chunk_table)
///
/// The chunk table describes the chunks contained in the `compressed_points` buffer
pub fn par_decompress_selective(
    compressed_points: &[u8],
    decompressed_points: &mut [u8],
    laz_vlr: &LazVlr,
    chunk_table: &[ChunkTableEntry],
    selection: DecompressionSelection,
) -> crate::Result<()> {
    // The chunk table may come from the data, so we can't completely trust it
    let mut compressed_points = compressed_points;
    let mut decompressed_points = decompressed_points;
    let mut decompression_jobs: Vec<(&[u8], &mut [u8])> = vec![];
    for entry in chunk_table {
        if decompressed_points.is_empty() {
            break;
        }
        let num_compressed_bytes = usize::try_from(entry.byte_count)
            .ok()
            .filter(|&n| n <= compressed_points.len())
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "chunk table describes more bytes than there are",
                )
            })?;
        let num_decompressed_bytes = entry
            .point_count
            .saturating_mul(laz_vlr.items_size())
            .min(decompressed_points.len() as u64) as usize;

        let (chunk_in, rest_in) = compressed_points.split_at(num_compressed_bytes);
        let (chunk_out, rest_out) =
            std::mem::take(&mut decompressed_points).split_at_mut(num_decompressed_bytes);
        decompression_jobs.push((chunk_in, chunk_out));
        compressed_points = rest_in;
        decompressed_points = rest_out;
    }

    decompression_jobs
        .into_par_iter()
        .map(|(chunk_in, chunk_out)| {
            let src = std::io::Cursor::new(chunk_in);
            let mut record_decompressor = record_decompressor_from_laz_items(laz_vlr.items(), src)?;
            record_decompressor.set_selection(selection);
            record_decompressor.decompress_many(chunk_out)?;
            Ok(())
        })
        .collect::<crate::Result<()>>()?;
    Ok(())
}

pub fn par_decompress(
    compressed_points: &[u8],
    decompressed_points: &mut [u8],
    laz_vlr: &LazVlr,
    chunk_table: &[ChunkTableEntry],
) -> crate::Result<()> {
    par_decompress_selective(
        compressed_points,
        decompressed_points,
        laz_vlr,
        chunk_table,
        DecompressionSelection::all(),
    )
}
