//! One task owns the output file and writes every chunk at its offset.

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::Error;

/// Chunks waiting to be written; bounds memory when the disk is slower than the network.
const QUEUE: usize = 256;

#[derive(Debug)]
pub struct Chunk {
    pub offset: u64,
    pub data: Bytes,
}

/// Opens `path` without truncating (so a resume keeps its bytes), preallocates `size` when known,
/// and writes chunks until every sender is dropped, then syncs to disk.
pub fn spawn_writer(path: &Path, size: Option<u64>) -> Result<(mpsc::Sender<Chunk>, JoinHandle<Result<(), Error>>), Error> {
    let mut file = OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
    if let Some(size) = size {
        file.set_len(size)?;
    }
    let (tx, mut rx) = mpsc::channel::<Chunk>(QUEUE);
    let handle = tokio::task::spawn_blocking(move || {
        while let Some(c) = rx.blocking_recv() {
            file.seek(SeekFrom::Start(c.offset))?;
            file.write_all(&c.data)?;
        }
        file.sync_all()?;
        Ok(())
    });
    Ok((tx, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    #[tokio::test]
    async fn out_of_order_chunks_land_at_offsets() {
        let dir = std::env::temp_dir().join(format!("sp-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        let _ = std::fs::remove_file(&path);
        let (tx, done) = spawn_writer(&path, Some(12)).unwrap();
        for off in [8u64, 0, 4] {
            let data: Vec<u8> = (off..off + 4).map(|i| i as u8).collect();
            tx.send(Chunk { offset: off, data: Bytes::from(data) }).await.unwrap();
        }
        drop(tx);
        done.await.unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), (0u8..12).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn reopen_keeps_existing_bytes() {
        let dir = std::env::temp_dir().join(format!("sp-writer2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        std::fs::write(&path, [9u8; 8]).unwrap();
        let (tx, done) = spawn_writer(&path, Some(8)).unwrap();
        tx.send(Chunk { offset: 4, data: Bytes::from_static(&[1, 1, 1, 1]) }).await.unwrap();
        drop(tx);
        done.await.unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [9, 9, 9, 9, 1, 1, 1, 1]);
    }
}
