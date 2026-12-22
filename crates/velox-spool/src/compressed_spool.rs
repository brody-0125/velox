use std::{
    fs::File,
    io::{self, BufWriter, Write},
};
use zstd::stream::write::Encoder;
/// Streaming writer. An urgent record finishes its frame before syncing the file;
/// an unfinished normal frame is not a complete durable checkpoint.
pub struct CompressedSpoolWriter {
    file: File,
    buf_capacity: usize,
    encoder: Option<Encoder<'static, BufWriter<File>>>,
}
impl CompressedSpoolWriter {
    pub fn new(file: File, buf_capacity: usize) -> io::Result<Self> {
        let encoder = Encoder::new(BufWriter::with_capacity(buf_capacity, file.try_clone()?), 1)?;
        Ok(Self {
            file,
            buf_capacity,
            encoder: Some(encoder),
        })
    }
    pub fn write_record(&mut self, record: &[u8]) -> io::Result<()> {
        self.encoder
            .as_mut()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .write_all(record)
    }
    pub fn write_urgent_record(&mut self, record: &[u8]) -> io::Result<()> {
        self.write_record(record)?;
        let mut writer = self
            .encoder
            .take()
            .ok_or(io::ErrorKind::BrokenPipe)?
            .finish()?;
        writer.flush()?;
        self.file.sync_data()?;
        self.encoder = Some(Encoder::new(
            BufWriter::with_capacity(self.buf_capacity, self.file.try_clone()?),
            1,
        )?);
        Ok(())
    }
    pub fn finish(mut self) -> io::Result<File> {
        if let Some(enc) = self.encoder.take() {
            let mut f = enc.finish()?;
            f.flush()?;
        }
        self.file.sync_data()?;
        Ok(self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urgent_frame_survives_before_final_finish() {
        let p = std::env::temp_dir().join(format!("velox-zstd-{}", crate::stamp()));
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .unwrap();
        let mut w = CompressedSpoolWriter::new(f, 64).unwrap();
        w.write_record(b"normal\n").unwrap();
        w.write_urgent_record(b"urgent\n").unwrap();
        assert_eq!(
            zstd::decode_all(std::fs::File::open(&p).unwrap()).unwrap(),
            b"normal\nurgent\n"
        );
        w.write_record(b"after\n").unwrap();
        w.finish().unwrap();
        assert_eq!(
            zstd::decode_all(std::fs::File::open(&p).unwrap()).unwrap(),
            b"normal\nurgent\nafter\n"
        );
        std::fs::remove_file(p).unwrap();
    }
}
