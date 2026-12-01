//! One task owns the output file and writes every chunk at its offset.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::Error;

/// Chunks waiting to be written; bounds memory when the disk is slower than the network.
const QUEUE: usize = 256;
/// How often written data is flushed to disk before it counts as `Written`.
const FLUSH_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug)]
pub struct Chunk {
    /// Segment this chunk belongs to (see `segments::Segments`).
    pub seg: usize,
    pub offset: u64,
    pub data: Bytes,
}

/// For each segment index, the end offset of its last chunk that is on disk (written and flushed).
/// Resume state is saved from this, so it never claims bytes still queued or only in the OS cache.
pub type Written = Arc<Mutex<HashMap<usize, u64>>>;

/// Opens `path` without truncating (so a resume keeps its bytes), preallocates `size` when known,
/// and writes chunks until every sender is dropped, then syncs to disk.
#[allow(clippy::type_complexity)]
pub fn spawn_writer(
    path: &Path,
    size: Option<u64>,
) -> Result<(mpsc::Sender<Chunk>, JoinHandle<Result<(), Error>>, Written), Error> {
    let mut file = OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
    if let Some(size) = size {
        file.set_len(size)?;
    }
    let (tx, mut rx) = mpsc::channel::<Chunk>(QUEUE);
    let written: Written = Arc::default();
    let w = written.clone();
    let handle = tokio::task::spawn_blocking(move || {
        let mut pending: HashMap<usize, u64> = HashMap::new();
        let mut last_flush = std::time::Instant::now();
        let publish = |pending: &mut HashMap<usize, u64>| w.lock().unwrap().extend(pending.drain());
        while let Some(c) = rx.blocking_recv() {
            file.seek(SeekFrom::Start(c.offset))?;
            file.write_all(&c.data)?;
            pending.insert(c.seg, c.offset + c.data.len() as u64);
            if last_flush.elapsed() >= FLUSH_EVERY {
                file.sync_data()?; // a power cut must not leave saved positions pointing at zeros
                publish(&mut pending);
                last_flush = std::time::Instant::now();
            }
        }
        file.sync_all()?;
        publish(&mut pending);
        Ok(())
    });
    Ok((tx, handle, written))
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
        let (tx, done, written) = spawn_writer(&path, Some(12)).unwrap();
        for off in [8u64, 0, 4] {
            let data: Vec<u8> = (off..off + 4).map(|i| i as u8).collect();
            tx.send(Chunk { seg: 0, offset: off, data: Bytes::from(data) }).await.unwrap();
        }
        drop(tx);
        done.await.unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), (0u8..12).collect::<Vec<_>>());
        assert_eq!(written.lock().unwrap()[&0], 8, "last chunk written for segment 0 ended at 4+4");
    }

    #[tokio::test]
    async fn reopen_keeps_existing_bytes() {
        let dir = std::env::temp_dir().join(format!("sp-writer2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        std::fs::write(&path, [9u8; 8]).unwrap();
        let (tx, done, _) = spawn_writer(&path, Some(8)).unwrap();
        tx.send(Chunk { seg: 0, offset: 4, data: Bytes::from_static(&[1, 1, 1, 1]) }).await.unwrap();
        drop(tx);
        done.await.unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [9, 9, 9, 9, 1, 1, 1, 1]);
    }
}
