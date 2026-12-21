//! A move's originals (decisions 2, 7; ADR-39-4): each file or link goes into X's trash once it
//! is at Y, all of one top into the same trash item; the top itself last, once nothing but
//! folders is left in it.

use std::path::PathBuf;

use super::db::{self, ItemState};
use super::{Run, Stop};
use crate::files::transfer::TransferKind;

const ITEM_GONE: &str = "ITEM_GONE";

/// What happens to the originals of a top.
enum Originals {
    /// Into the trash, or deleted (`forever`).
    Go { forever: bool },
    /// They stay where they are (no trash, and the user kept them).
    Stay,
}

impl Run {
    /// The top row of the top item `i` is under.
    fn top_of(&self, i: usize) -> Option<usize> {
        let top = &self.items[i].top;
        self.items
            .iter()
            .position(|it| &it.top == top && it.rel.is_empty())
    }

    /// Its drive's trash takes it; without one, the user's answer (decision 14).
    fn originals(&self, top: Option<usize>) -> Originals {
        if top.and_then(|t| self.items[t].trash) == Some(true) {
            return Originals::Go { forever: false };
        }
        match self.transfer().no_trash.as_deref() {
            Some("delete") => Originals::Go { forever: true },
            _ => Originals::Stay,
        }
    }

    /// The trash item of top `t`, written for the next file of it.
    async fn keep_entry(&mut self, t: Option<usize>, entry: Option<String>) {
        let (Some(t), Some(entry)) = (t, entry) else {
            return;
        };
        if self.items[t].entry.as_deref() == Some(entry.as_str()) {
            return;
        }
        let _ = db::set_entry(&self.ctx.db, &self.ctx.t, self.items[t].seq, &entry).await;
        self.items[t].entry = Some(entry);
    }

    /// The original of item `i`, which is at Y now, goes (I3b); when it cannot, the item failed
    /// and the original stays.
    pub(super) async fn trash_original(&mut self, i: usize, again: bool) -> Result<(), Stop> {
        let t = self.top_of(i);
        let forever = match self.originals(t) {
            Originals::Go { forever } => forever,
            Originals::Stay => {
                self.set_item(i, ItemState::Done, None, None, false).await;
                return Ok(());
            }
        };
        let entry = if forever {
            None
        } else {
            t.and_then(|t| self.items[t].entry.clone())
        };
        let (top, rel) = (PathBuf::from(&self.items[i].top), self.items[i].rel.clone());
        let from = self.ctx.from.clone();
        let (top, rel, entry) = (&top, rel.as_str(), entry.as_deref());
        let mut sent = 0;
        let gone = self
            .must(&from, |x| {
                sent += 1;
                async move { x.trash(top, rel, entry, forever).await }
            })
            .await?;
        // Sent before (its answer lost, or the run stopped before it was written): gone now
        // means it went then. Which trash item it went into is not known.
        let again = again || sent > 1;
        match gone {
            Ok(entry) => {
                self.keep_entry(t, entry).await;
                self.set_item(i, ItemState::Done, None, None, false).await;
            }
            Err(e) if again && e.code() == Some(ITEM_GONE) => {
                self.set_item(i, ItemState::Done, None, None, false).await;
            }
            Err(e) => {
                self.set_item(i, ItemState::Failed, Some(&e), None, false)
                    .await;
            }
        }
        Ok(())
    }

    /// The end of top `top` of a move: a folder goes once only folders are left in it; when
    /// something is (`NOT_EMPTY`) it stays, which is no failure of its own.
    pub(super) async fn close_top(&mut self, top: &str) -> Result<(), Stop> {
        if !self.transfer().is_move {
            return Ok(());
        }
        let Some(t) = self
            .items
            .iter()
            .position(|it| it.top == top && it.rel.is_empty())
        else {
            return Ok(());
        };
        if self.items[t].kind != Some(TransferKind::Dir) {
            return Ok(());
        }
        // A folder that did not arrive may hold nothing, and X would let it go: only a file or
        // link left in it keeps it there by itself.
        let folder_failed = self.items.iter().any(|it| {
            it.top == top && it.kind == Some(TransferKind::Dir) && it.state == ItemState::Failed
        });
        if folder_failed {
            return Ok(());
        }
        let Originals::Go { forever } = self.originals(Some(t)) else {
            return Ok(());
        };
        let entry = if forever {
            None
        } else {
            self.items[t].entry.clone()
        };
        let from = self.ctx.from.clone();
        let (top, entry) = (&PathBuf::from(top), entry.as_deref());
        let gone = self
            .must(
                &from,
                |x| async move { x.trash(top, "", entry, forever).await },
            )
            .await?;
        if let Ok(entry) = gone {
            self.keep_entry(Some(t), entry).await;
        }
        Ok(())
    }
}
