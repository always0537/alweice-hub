use std::path::PathBuf;

use hub_files::transfer::TransferKind;

use super::db::{self, ItemState};
use super::{Run, Stop};

const ITEM_GONE: &str = "ITEM_GONE";

enum Originals {
    Go { forever: bool },
    Stay,
}

impl Run {
    fn top_of(&self, i: usize) -> Option<usize> {
        let top = &self.items[i].top;
        self.items
            .iter()
            .position(|it| &it.top == top && it.rel.is_empty())
    }

    fn originals(&self, top: Option<usize>) -> Originals {
        if top.and_then(|t| self.items[t].trash) == Some(true) {
            return Originals::Go { forever: false };
        }
        match self.transfer().no_trash.as_deref() {
            Some("delete") => Originals::Go { forever: true },
            _ => Originals::Stay,
        }
    }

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
