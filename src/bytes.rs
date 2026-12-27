//! Where a decoder takes its compressed bytes from.
use std::io::Read;

/// The bytes an arithmetic decoder shifts in.
pub trait ByteSource {
    fn first_bytes(&mut self) -> std::io::Result<[u8; 4]>;

    /// The next 4 bytes, most significant first, without taking them, where
    /// that is cheap; bytes past the end are 0.
    const PEEKS: bool;
    fn peek(&self) -> u32;
    /// Take `count` peeked bytes; fails past the end.
    fn take(&mut self, count: u32) -> std::io::Result<()>;
    fn next_byte(&mut self) -> std::io::Result<u8>;
}

impl<R: Read> ByteSource for R {
    fn first_bytes(&mut self) -> std::io::Result<[u8; 4]> {
        let mut bytes = [0; 4];
        self.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    const PEEKS: bool = false;
    fn peek(&self) -> u32 {
        unreachable!()
    }
    fn take(&mut self, _count: u32) -> std::io::Result<()> {
        unreachable!()
    }

    #[inline]
    fn next_byte(&mut self) -> std::io::Result<u8> {
        let mut byte = [0];
        self.read_exact(&mut byte)?;
        Ok(byte[0])
    }
}

/// The compressed bytes of one layer.
#[derive(Default)]
pub struct LayerBytes {
    /// The layer and, once `start` was called, 4 zero bytes.
    data: Vec<u8>,
    at: usize,
}

const PADDING: usize = 4;

impl LayerBytes {
    /// The buffer to fill with the next layer; `start` must follow.
    pub(crate) fn restart(&mut self) -> &mut Vec<u8> {
        self.at = usize::MAX;
        &mut self.data
    }

    /// Read the buffer from its beginning.
    pub(crate) fn start(&mut self) {
        self.data.extend_from_slice(&[0; PADDING]);
        self.at = 0;
    }
}

impl ByteSource for LayerBytes {
    fn first_bytes(&mut self) -> std::io::Result<[u8; 4]> {
        let bytes = self.peek().to_be_bytes();
        self.take(4)?;
        Ok(bytes)
    }

    const PEEKS: bool = true;

    #[inline(always)]
    fn peek(&self) -> u32 {
        match self.data.get(self.at..) {
            Some([a, b, c, d, ..]) => u32::from_be_bytes([*a, *b, *c, *d]),
            _ => 0,
        }
    }

    #[inline(always)]
    fn take(&mut self, count: u32) -> std::io::Result<()> {
        let end = self.at.wrapping_add(count as usize);
        if end.wrapping_add(PADDING) > self.data.len() || end < self.at {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.at = end;
        Ok(())
    }

    #[inline(always)]
    fn next_byte(&mut self) -> std::io::Result<u8> {
        let byte = (self.peek() >> 24) as u8;
        self.take(1)?;
        Ok(byte)
    }
}
