//! The windows open over the service: what each is told, whether one is in front, and what waits for the next.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::link::News;

/// How often a quiet window is written to, to learn that it is gone.
const STILL: Duration = Duration::from_secs(3);

/// How long a window has to be written to before it counts as stuck.
const TOLD: Duration = Duration::from_secs(2);

/// How long a window that was started may take to say hello before another is started in its place.
const OPENING: Duration = Duration::from_secs(20);

/// Something to tell a window, and who hears that it was written.
struct Post {
    news: News,
    written: Sender<()>,
}

struct Open {
    id: u64,
    front: bool,
    line: Sender<Post>,
}

#[derive(Default)]
struct State {
    open: Vec<Open>,
    /// What the next window hears first.
    waiting: Vec<News>,
    /// When a window was started that has not said hello yet.
    opening: Option<Instant>,
}

/// The windows open over the service.
#[derive(Default)]
pub struct Windows {
    state: Mutex<State>,
    last: AtomicU64,
}

/// A window's end of the line, for the thread that writes to it.
pub struct Line {
    pub id: u64,
    posts: Receiver<Post>,
}

impl Windows {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a window that said hello; the line it is told things by, with what waited for it already on it.
    pub fn join(&self, front: bool) -> Line {
        let (line, posts) = channel();
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let mut state = self.state();
        for news in state.waiting.drain(..) {
            // Nobody waits to hear that it was written.
            let _ = line.send(Post {
                news,
                written: channel().0,
            });
        }
        state.opening = None;
        state.open.push(Open { id, front, line });
        Line { id, posts }
    }

    /// Lets a window go; whether it was the last.
    pub fn leave(&self, id: u64) -> bool {
        let mut state = self.state();
        state.open.retain(|window| window.id != id);
        state.open.is_empty()
    }

    /// Lets every window go: each hears its line end, and looks for the next service.
    pub fn close(&self) {
        self.state().open.clear();
    }

    /// Keeps whether a window is in front.
    pub fn set_front(&self, id: u64, front: bool) {
        if let Some(window) = self.state().open.iter_mut().find(|window| window.id == id) {
            window.front = front;
        }
    }

    /// Whether the person has a window in front.
    pub fn front(&self) -> bool {
        self.state().open.iter().any(|window| window.front)
    }

    /// Tells a window of `news`; whether one heard it. One that cannot be written to is let go.
    pub fn tell(&self, news: &News) -> bool {
        let lines: Vec<(u64, Sender<Post>)> = self.state().open.iter().map(|w| (w.id, w.line.clone())).collect();
        for (id, line) in lines {
            let (written, heard) = channel();
            let post = Post {
                news: news.clone(),
                written,
            };
            if line.send(post).is_ok() && heard.recv_timeout(TOLD).is_ok() {
                return true;
            }
            self.leave(id);
        }
        false
    }

    /// Tells every window of `news`, without waiting for any.
    pub fn tell_all(&self, news: &News) {
        for window in &self.state().open {
            let _ = window.line.send(Post {
                news: news.clone(),
                written: channel().0,
            });
        }
    }

    /// Keeps `news` for the next window; whether one has to be started for it, as none is on its way.
    pub fn await_next(&self, news: News) -> bool {
        let mut state = self.state();
        state.waiting.push(news);
        let start = state.opening.is_none_or(|since| since.elapsed() > OPENING);
        if start {
            state.opening = Some(Instant::now());
        }
        start
    }

    /// The window that was started ended without a hello: the next request starts another.
    pub fn failed(&self) {
        let mut state = self.state();
        if state.opening.take().is_some() {
            state.waiting.clear();
        }
    }
}

impl Line {
    /// Writes what the window is told, until it is let go or cannot be written to.
    pub fn write(&self, to: &mut dyn Write) {
        loop {
            let (news, written) = match self.posts.recv_timeout(STILL) {
                Ok(post) => (post.news, Some(post.written)),
                Err(RecvTimeoutError::Timeout) => (News::Still, None),
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let Ok(said) = serde_json::to_string(&news) else {
                continue;
            };
            if writeln!(to, "{said}").and_then(|()| to.flush()).is_err() {
                return;
            }
            if let Some(written) = written {
                let _ = written.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use super::*;

    /// A window that is gone: nothing can be written to it.
    struct Gone;

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The lines a window hears until it is let go.
    fn hear(line: &Line) -> Vec<News> {
        let mut said = Vec::new();
        line.write(&mut said);
        String::from_utf8(said)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn a_window_hears_what_it_is_told() {
        let windows = Arc::new(Windows::default());
        let line = windows.join(true);
        let id = line.id;
        let hearing = std::thread::spawn(move || hear(&line));

        let told = windows.tell(&News::Open(Some(7)));
        windows.leave(id);

        assert!(told);
        assert!(hearing.join().unwrap().contains(&News::Open(Some(7))));
    }

    #[test]
    fn a_window_that_died_is_let_go_and_is_no_longer_in_front() {
        let windows = Arc::new(Windows::default());
        let line = windows.join(true);
        let writing = std::thread::spawn(move || line.write(&mut Gone));

        let told = windows.tell(&News::Open(None));
        writing.join().unwrap();

        assert!(!told && !windows.front());
    }

    #[test]
    fn what_waits_for_a_window_starts_one_and_is_the_first_it_hears() {
        let windows = Windows::default();

        let starts = [News::Open(None), News::Open(Some(3))].map(|news| windows.await_next(news));
        let line = windows.join(false);
        windows.leave(line.id);

        assert_eq!(starts, [true, false]);
        assert_eq!(hear(&line), [News::Open(None), News::Open(Some(3))]);
    }

    #[test]
    fn a_window_that_did_not_open_does_not_keep_the_next_from_opening() {
        let windows = Windows::default();
        windows.await_next(News::Open(None));

        windows.failed();

        assert!(windows.await_next(News::Open(None)));
    }

    #[test]
    fn the_last_window_to_leave_says_so() {
        let windows = Windows::default();
        let (first, second) = (windows.join(true), windows.join(false));

        assert_eq!([windows.leave(first.id), windows.leave(second.id)], [false, true]);
    }
}
