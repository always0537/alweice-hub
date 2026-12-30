use std::io;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use axum::body::Bytes;
use hub_platform::pty::Pty;

use crate::db::EndReason;
use crate::input::Input;
use crate::screen::Screen;
use crate::terminals::lock;
use crate::viewer::{Colors, Joining, Viewer};

#[cfg(test)]
mod tests;

pub(crate) const FIRST_SIZE: Size = Size { cols: 80, rows: 24 };
const HISTORY_LINES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Size {
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

pub(crate) struct Page {
    pub(crate) size: Size,
    pub(crate) mine: bool,
    pub(crate) drawing: Vec<u8>,
}

struct Shell {
    pty: Arc<dyn Pty>,
    input: Arc<Input>,
}

struct Shown {
    screen: Option<Screen>,
    size: Size,
    shell: Option<Shell>,
    end: Option<EndReason>,
    is_output_over: bool,
    viewers: Vec<Weak<Viewer>>,
}

pub(crate) struct Display(Mutex<Shown>);

impl Display {
    pub(crate) fn of(pty: Arc<dyn Pty>, input: Input) -> Display {
        let Size { cols, rows } = FIRST_SIZE;
        Display(Mutex::new(Shown {
            screen: Some(Screen::new(cols, rows, HISTORY_LINES)),
            size: FIRST_SIZE,
            shell: Some(Shell {
                pty,
                input: Arc::new(input),
            }),
            end: None,
            is_output_over: false,
            viewers: Vec::new(),
        }))
    }

    pub(crate) fn without_screen(end: Option<EndReason>) -> Display {
        Display(Mutex::new(Shown {
            screen: None,
            size: FIRST_SIZE,
            shell: None,
            end,
            is_output_over: true,
            viewers: Vec::new(),
        }))
    }

    fn shown(&self) -> MutexGuard<'_, Shown> {
        lock(&self.0)
    }

    pub(crate) fn feed(&self, bytes: &[u8]) {
        let mut shown = self.shown();
        let Some(screen) = &mut shown.screen else {
            return;
        };
        let answer = screen.feed(bytes);
        if let Some(shell) = &shown.shell {
            shell.input.answer(answer);
        }
        let viewers = shown.viewers();
        if !viewers.is_empty() {
            let bytes = Bytes::copy_from_slice(bytes);
            viewers.iter().for_each(|v| v.show(bytes.clone()));
        }
    }

    pub(crate) fn output_is_over(&self) {
        let mut shown = self.shown();
        if !shown.is_output_over {
            shown.is_output_over = true;
            shown.tell_end();
        }
    }

    pub(crate) fn end(&self, reason: EndReason, is_all_ended: bool) {
        let mut shown = self.shown();
        shown.shell = None;
        shown.end = Some(reason);
        shown.is_output_over |= !is_all_ended;
        shown.tell_end();
    }

    pub(crate) fn send_everyone_away(&self, code: u16) {
        self.shown()
            .viewers()
            .iter()
            .for_each(|v| v.send_away(code));
    }

    pub(crate) fn join(&self, is_owner: bool) -> Arc<Viewer> {
        let mut shown = self.shown();
        let is_alone = shown.viewers().is_empty();
        let input = shown.shell.as_ref().filter(|_| is_owner);
        let viewer = Arc::new(Viewer::new(Joining {
            is_owner,
            is_alone,
            has_screen: shown.screen.is_some(),
            input: input.map_or_else(Weak::new, |shell| Arc::downgrade(&shell.input)),
            end: shown.end.filter(|_| shown.is_output_over),
        }));
        shown.viewers.push(Arc::downgrade(&viewer));
        viewer
    }

    pub(crate) fn sized(&self, viewer: &Viewer, size: Size, claim: bool) -> io::Result<()> {
        let mut shown = self.shown();
        let opens_alone = viewer.takes_the_size_by_opening();
        let is_free = opens_alone && !shown.viewers().iter().any(|v| v.has_the_size());
        let resized = if claim || is_free || viewer.has_the_size() {
            shown.give_the_size_to(viewer, size)
        } else {
            Ok(())
        };
        viewer.stop_waiting_for_a_size();
        resized
    }

    pub(crate) fn colored(&self, viewer: &Viewer, colors: Colors) {
        let mut shown = self.shown();
        viewer.set_colors(colors);
        if viewer.has_the_size() {
            shown.use_colors_of(viewer);
        }
    }

    pub(crate) fn page(&self, viewer: &Viewer) -> Option<Page> {
        let mut shown = self.shown();
        let size = shown.size;
        let drawing = shown.screen.as_mut()?.snapshot();
        viewer.takes_screen(drawing.len());
        Some(Page {
            size,
            mine: viewer.has_the_size(),
            drawing,
        })
    }
}

impl Shown {
    fn viewers(&mut self) -> Vec<Arc<Viewer>> {
        self.viewers.retain(|viewer| viewer.strong_count() > 0);
        self.viewers.iter().filter_map(Weak::upgrade).collect()
    }

    fn tell_end(&mut self) {
        if let Some(reason) = self.end.filter(|_| self.is_output_over) {
            self.viewers().iter().for_each(|v| v.ended(reason));
        }
    }

    fn give_the_size_to(&mut self, viewer: &Viewer, size: Size) -> io::Result<()> {
        let (Some(shell), Some(screen)) = (&self.shell, &mut self.screen) else {
            return Ok(());
        };
        if size == self.size && viewer.has_the_size() {
            return Ok(());
        }
        if size != self.size {
            shell.pty.resize(size.cols, size.rows)?;
            screen.resize(size.cols, size.rows);
            self.size = size;
        }
        let viewers = self.viewers();
        viewers.iter().for_each(|v| v.set_has_the_size(false));
        viewer.set_has_the_size(true);
        self.use_colors_of(viewer);
        viewers.iter().for_each(|v| v.needs_screen());
        Ok(())
    }

    fn use_colors_of(&mut self, viewer: &Viewer) {
        if let (Some(screen), Some(Colors { fg, bg })) = (&mut self.screen, viewer.colors()) {
            screen.set_colors(fg, bg);
        }
    }
}
