//! Web sources (Prism patch): pieces the embedding app downloads over HTTP from links to the
//! torrent's own files, and hands in here. A web source reserves a piece the way a peer does,
//! so peers and web sources never download the same piece, and every piece is checked against
//! the torrent's hash before it counts.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;

use anyhow::{Context, bail};
use librqbit_core::lengths::ValidPieceIndex;
use peer_binary_protocol::Piece;

use super::{TorrentStateLive, TorrentStateLocked};
use crate::chunk_tracker::ChunkMarkingResult;

/// The part of a piece that lies in one file of the torrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebSeedSpan {
    /// Index of the file in the torrent.
    pub file: usize,
    /// Where the span starts in that file.
    pub offset: u64,
    pub len: u64,
    /// A padding file: zeros, not downloaded.
    pub padding: bool,
}

impl TorrentStateLive {
    pub fn webseed_total_pieces(&self) -> u32 {
        self.lengths.total_pieces()
    }

    /// The files (and where in them) piece `piece` is made of.
    pub fn webseed_spans(&self, piece: u32) -> Vec<WebSeedSpan> {
        let Some(idx) = self.lengths.validate_piece_index(piece) else {
            return Vec::new();
        };
        let mut start = self.lengths.piece_offset(idx);
        let mut left = self.lengths.piece_length(idx) as u64;
        let mut out = Vec::new();
        for (file, fi) in self.metadata.file_infos.iter().enumerate() {
            if left == 0 {
                break;
            }
            if start >= fi.len {
                start -= fi.len;
                continue;
            }
            let len = left.min(fi.len - start);
            out.push(WebSeedSpan {
                file,
                offset: start,
                len,
                padding: fi.attrs.padding,
            });
            left -= len;
            start = 0;
        }
        out
    }

    /// Reserves a needed piece that `can_fetch` accepts for the web source `who` (a handle no
    /// peer uses). Takes from the end of the queue: peers work from the front.
    pub fn webseed_acquire(&self, who: SocketAddr, can_fetch: impl Fn(u32) -> bool) -> Option<u32> {
        let mut g = self.lock_write("webseed_acquire");
        let TorrentStateLocked {
            pieces,
            file_priorities,
            ..
        } = &mut **g;
        let pieces = pieces.as_mut()?;
        let queued: Vec<ValidPieceIndex> = pieces
            .chunks()
            .iter_queued_pieces(file_priorities, &self.metadata.file_infos)
            .collect();
        let piece = queued.into_iter().rev().find(|p| can_fetch(p.get()))?;
        pieces.reserve_for_web(piece, who);
        Some(piece.get())
    }

    /// Gives back the pieces `who` reserved and has not handed in (its download failed).
    pub fn webseed_release(&self, who: SocketAddr) {
        let released = self
            .lock_write("webseed_release")
            .get_pieces_mut()
            .map(|p| p.release_pieces_owned_by(who))
            .unwrap_or(0);
        if released > 0 {
            self.new_pieces_notify.notify_waiters();
        }
    }

    /// Hands in piece `piece`, downloaded for `who`. `Ok(true)`: checked and saved.
    /// `Ok(false)`: no longer `who`'s to write (a peer took it over, or the torrent paused).
    /// `Err`: the data does not match the torrent (the piece goes back in the queue), or the
    /// disk failed.
    pub fn webseed_write(&self, who: SocketAddr, piece: u32, data: &[u8]) -> anyhow::Result<bool> {
        let idx = self
            .lengths
            .validate_piece_index(piece)
            .context("invalid piece")?;
        if data.len() != self.lengths.piece_length(idx) as usize {
            bail!("wrong piece length");
        }
        // As for a peer: while the per-piece lock is held, nobody can take the piece over.
        let ppl = {
            let g = self.lock_read("webseed_owner");
            let ppl = self.per_piece_locks.get(idx.get_usize()).map(|l| l.read());
            match g.get_pieces()?.get_inflight(idx) {
                Some(inflight) if inflight.peer == who => {}
                _ => return Ok(false),
            }
            ppl
        };
        let first = self
            .lengths
            .iter_chunk_infos(idx)
            .next()
            .context("empty piece")?;
        self.file_ops()
            .write_chunk(who, &Piece::from_data(piece, 0, data), &first)?;
        {
            let mut g = self.lock_write("webseed_mark");
            let pieces = g.get_pieces_mut()?;
            let mut complete = false;
            for c in self.lengths.iter_chunk_infos(idx) {
                let (s, e) = (c.offset as usize, c.offset as usize + c.size as usize);
                match pieces.mark_chunk_downloaded(&Piece::from_data(piece, c.offset, &data[s..e])) {
                    Some(ChunkMarkingResult::Completed) => complete = true,
                    Some(ChunkMarkingResult::PreviouslyCompleted) => return Ok(false),
                    _ => {}
                }
            }
            if !complete {
                bail!("piece {piece} not complete after all its chunks");
            }
            pieces.take_inflight(idx);
        }
        drop(ppl);

        if !self.file_ops().check_piece(idx)? {
            self.lock_write("webseed_broken")
                .get_pieces_mut()?
                .mark_piece_hash_failed(idx);
            self.new_pieces_notify.notify_waiters();
            bail!("piece {piece} from the web source does not match the torrent");
        }
        self.lock_write("webseed_ok")
            .get_pieces_mut()?
            .mark_piece_hash_ok(idx);
        let len = data.len() as u64;
        self.stats
            .downloaded_and_checked_bytes
            .fetch_add(len, Ordering::Release);
        self.stats
            .downloaded_and_checked_pieces
            .fetch_add(1, Ordering::Release);
        self.stats.have_bytes.fetch_add(len, Ordering::Relaxed);
        self.stats.fetched_bytes.fetch_add(len, Ordering::Relaxed);
        self.session_stats
            .counters
            .fetched_bytes
            .fetch_add(len, Ordering::Relaxed);
        self.on_piece_completed(idx)?;
        self.transmit_haves(idx);
        Ok(true)
    }
}
