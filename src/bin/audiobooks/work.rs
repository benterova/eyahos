// SPDX-License-Identifier: GPL-3.0-only

//! What takes longer than a frame, in threads of its own. Results come back as messages.

use crate::Message;
use crate::art::Painter;
use audiobooks::covers;
use audiobooks::import::{self, Candidate};
use audiobooks::library::{Book, Library, look};
use audiobooks::paths::Dirs;
use notify::{RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

pub type Sender = UnboundedSender<Message>;

fn thread(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(err) = std::thread::Builder::new().name(name.into()).spawn(work) {
        tracing::error!("cannot start a thread: {err}");
    }
}

/// Looks for new files.
pub fn scan(library: &Library, roots: Vec<PathBuf>, sender: Sender) {
    let known = library.files.clone();
    thread("scan", move || {
        let mut told = Instant::now();
        let found = look(&known, &roots, |done, all| {
            if told.elapsed() > Duration::from_millis(400) {
                told = Instant::now();
                let _ = sender.send(Message::Scanning(done, all));
            }
            true
        });
        let _ = sender.send(Message::Scanned(Arc::new(std::sync::Mutex::new(Some(found)))));
    });
}

/// Makes the covers of these books.
pub fn covers(dirs: Dirs, books: Vec<Book>, sender: Sender) {
    thread("covers", move || {
        let mut painter = None;
        let mut ready = Vec::new();
        let mut told = Instant::now();
        for book in books {
            let paint = |size| painter.get_or_insert_with(Painter::new).cover(&book, size);
            // A picture that cannot be read must not stop the others.
            match covers::make(&dirs, &book, paint) {
                Ok(_) => ready.push(book.id),
                Err(err) => tracing::warn!("no cover for {}: {err}", book.title()),
            }
            if told.elapsed() > Duration::from_millis(300) {
                told = Instant::now();
                let _ = sender.send(Message::Covers(std::mem::take(&mut ready)));
            }
        }
        let _ = sender.send(Message::Covers(ready));
    });
}

/// Tells when something in the folders changes, a moment after it has become quiet. It ends with the receiver.
pub fn watch(roots: Vec<PathBuf>, sender: Sender) -> Option<notify::RecommendedWatcher> {
    let (changes, receiver) = std::sync::mpsc::channel();
    let ours = roots.clone();
    let handler = move |event: notify::Result<notify::Event>| {
        // Reading a file is an event as well, and the folder above is watched only for the folder itself.
        let concerns = |path: &PathBuf| ours.iter().any(|root| path.starts_with(root) || root.starts_with(path));
        if event.is_ok_and(|event| !event.kind.is_access() && event.paths.iter().any(concerns)) {
            let _ = changes.send(());
        }
    };
    let mut watcher = notify::recommended_watcher(handler).inspect_err(|err| tracing::warn!("cannot watch folders: {err}")).ok()?;
    for root in &roots {
        if let Err(err) = watcher.watch(root, RecursiveMode::Recursive) {
            tracing::info!("cannot watch {}: {err}", root.display());
        }
        // A folder that is not there now may come back, as on a memory card.
        if let Some(parent) = root.ancestors().skip(1).find(|path| path.exists()) {
            let _ = watcher.watch(parent, RecursiveMode::NonRecursive);
        }
    }
    thread("watch", move || {
        while receiver.recv().is_ok() {
            while receiver.recv_timeout(Duration::from_secs(2)).is_ok() {}
            if sender.send(Message::Changed).is_err() {
                return;
            }
        }
    });
    Some(watcher)
}

/// Lists what can be added from the folder for downloads.
pub fn downloads(dirs: &Dirs, sender: Sender) {
    let folder = dirs.downloads();
    thread("downloads", move || {
        let _ = sender.send(Message::Downloads(import::candidates(&folder)));
    });
}

/// Finds out what the chosen files and folders are.
pub fn inspect(paths: Vec<PathBuf>, sender: Sender) {
    thread("inspect", move || {
        let found = paths.iter().filter_map(|path| import::candidate(path)).collect();
        let _ = sender.send(Message::Chosen(found));
    });
}

pub fn import(candidates: Vec<Candidate>, root: PathBuf, keep: bool, cancel: Arc<AtomicBool>, sender: Sender) {
    thread("import", move || {
        let mut done = 0;
        let mut told = Instant::now();
        for (at, candidate) in candidates.iter().enumerate() {
            let _ = sender.send(Message::Importing(at, done));
            let mut progress = |bytes| {
                done += bytes;
                if told.elapsed() > Duration::from_millis(200) {
                    told = Instant::now();
                    let _ = sender.send(Message::Importing(at, done));
                }
            };
            let result = import::import(candidate, &root, keep, &mut import::Work { cancel: &cancel, progress: &mut progress });
            let stop = result == Err(import::Error::Cancelled);
            let _ = sender.send(Message::Imported(at, result.map(drop)));
            if stop {
                break;
            }
        }
        let _ = sender.send(Message::ImportDone);
    });
}

/// Moves the files of a book to the trash, with everything else in its folder if the folder is only for this book.
pub fn trash(book: Book, others: Vec<PathBuf>, sender: Sender) {
    thread("trash", move || {
        let folder = book.folder();
        let own = folder != book.root && folder.starts_with(&book.root) && !others.iter().any(|path| path.starts_with(&folder));
        let result = if own { audiobooks::trash::put(&folder) } else { book.paths().filter(|path| path.exists()).try_for_each(|path| audiobooks::trash::put(&path)) };
        let _ = sender.send(Message::Trashed(book.id, result.map_err(|err| err.to_string())));
    });
}
