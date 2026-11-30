//! A message on the pipe: its length (32 bits, little endian), then that many bytes of JSON.

use std::io::{self, ErrorKind, Read, Write};

/// No message is bigger. A length above this ends the connection before anything is allocated for it.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

pub fn write(to: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(io::Error::new(ErrorKind::InvalidInput, "the message is too large"));
    }
    // one write for the whole frame
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend((payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    to.write_all(&frame)
}

/// The next message; `None` when the other side closed the pipe between two messages.
pub fn read(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 4];
    let mut filled = 0;
    while filled < length.len() {
        match from.read(&mut length[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(ErrorKind::InvalidData, format!("a message of {length} bytes is too large")));
    }
    let mut payload = vec![0; length];
    from.read_exact(&mut payload)?;
    Ok(Some(payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives its bytes a few at a time, as a pipe may.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let count = into.len().min(self.0.len()).min(3);
            into[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    #[test]
    fn messages_come_out_as_they_went_in() {
        let mut bytes = Vec::new();
        write(&mut bytes, b"first message").unwrap();
        write(&mut bytes, b"").unwrap();
        write(&mut bytes, b"third").unwrap();
        let mut from = Trickle(&bytes);
        assert_eq!(read(&mut from).unwrap().unwrap(), b"first message");
        assert_eq!(read(&mut from).unwrap().unwrap(), b"");
        assert_eq!(read(&mut from).unwrap().unwrap(), b"third");
        assert!(read(&mut from).unwrap().is_none(), "a clean end");
    }

    #[test]
    fn a_cut_message_is_an_error() {
        let mut bytes = Vec::new();
        write(&mut bytes, b"hello").unwrap();
        for cut in [1, 3, 5, bytes.len() - 1] {
            assert!(read(&mut Trickle(&bytes[..cut])).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn a_huge_length_is_refused_before_anything_is_allocated() {
        let bytes = u32::MAX.to_le_bytes();
        assert_eq!(read(&mut &bytes[..]).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(write(&mut Vec::new(), &vec![0; MAX_FRAME + 1]).is_err());
    }
}
