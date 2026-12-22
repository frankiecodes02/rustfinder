//! Background threads: one answers queries, one keeps the index up to date.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::SystemTime,
};

use crate::{
    index::{self, Index},
    search::{self, Hit},
};

pub const MAX_HITS: usize = 50;

enum Request {
    Query(String),
    Index(Arc<Index>),
}

pub enum Event {
    Results { query: String, hits: Vec<Hit>, total: usize },
    /// An index is in use. `fresh` once the disk has been walked again.
    Ready { files: usize, unreadable: usize, fresh: bool },
    Failed(String),
}

pub struct Worker {
    requests: Sender<Request>,
    refreshes: Sender<()>,
    pub events: Receiver<Event>,
}

impl Worker {
    /// `wake` is called whenever an event is waiting. The returned handle ends
    /// once the worker is dropped and any running refresh has been saved.
    pub fn start(wake: impl Fn() + Clone + Send + 'static) -> (Self, JoinHandle<()>) {
        let (requests, inbox) = channel();
        let (outbox, events) = channel();
        let send = move |event| {
            let _ = outbox.send(event);
            wake();
        };
        let cache = dirs::cache_dir().map(|dir| dir.join("rustfinder"));

        let answer = send.clone();
        let cached = cache.clone();
        thread::spawn(move || {
            let index = cached.and_then(|dir| Index::load(&dir.join("index.bin")));
            if let Some(index) = &index {
                answer(Event::Ready { files: index.len(), unreadable: 0, fresh: false });
            }
            answer_queries(inbox, index.map(Arc::new), answer);
        });

        let to_searcher = requests.clone();
        let (refreshes, wanted) = channel();
        let refresher = thread::spawn(move || {
            let publish = |index: Index| {
                let index = Arc::new(index);
                let (files, unreadable) = (index.len(), index.unreadable);
                let _ = to_searcher.send(Request::Index(index.clone()));
                send(Event::Ready { files, unreadable, fresh: true });
                index
            };
            while wanted.recv().is_ok() {
                if let Err(e) = refresh(cache.as_deref(), &publish) {
                    send(Event::Failed(format!("Indexing failed: {e}")));
                }
            }
        });
        let worker = Self { requests, refreshes, events };
        worker.refresh();
        (worker, refresher)
    }

    /// Walk the disk again.
    pub fn refresh(&self) {
        let _ = self.refreshes.send(());
    }

    pub fn query(&self, query: &str) {
        let _ = self.requests.send(Request::Query(query.to_owned()));
    }
}

fn answer_queries(inbox: Receiver<Request>, mut index: Option<Arc<Index>>, send: impl Fn(Event)) {
    let mut query = String::new();
    while let Ok(first) = inbox.recv() {
        // Skip straight to the newest state if typing got ahead of us.
        for request in std::iter::once(first).chain(inbox.try_iter()) {
            match request {
                Request::Query(q) => query = q,
                Request::Index(i) => index = Some(i),
            }
        }
        let Some(index) = &index else { continue };
        let (mut hits, total) = search::search(index, &query, MAX_HITS);
        // The index may predate a deletion.
        hits.retain(|hit| {
            !matches!(fs::symlink_metadata(hit.path()), Err(e) if e.kind() == io::ErrorKind::NotFound)
        });
        send(Event::Results { query: query.clone(), hits, total });
    }
}

/// Walk the disk and save the result. Only one process walks at a time: others
/// wait for it and pick up the index it saved.
fn refresh(cache: Option<&Path>, publish: impl Fn(Index) -> Arc<Index>) -> io::Result<()> {
    let started = SystemTime::now();
    let mut lock = None;
    let mut file: Option<PathBuf> = None;
    if let Some(dir) = cache {
        fs::create_dir_all(dir)?;
        let held = fs::File::create(dir.join("lock"))?;
        held.lock()?;
        lock = Some(held);
        let path = dir.join("index.bin");
        let saved_since = fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|t| t > started);
        if saved_since && let Some(index) = Index::load(&path) {
            publish(index);
            return Ok(());
        }
        file = Some(path);
    }
    let (roots, skip) = index::roots();
    // A pool of its own, so that a long walk never holds up a search.
    let pool = rayon::ThreadPoolBuilder::new().build().map_err(io::Error::other)?;
    let index = publish(pool.install(|| Index::build(&roots, &skip))?);
    if let Some(path) = file {
        index.save(&path)?;
    }
    drop(lock);
    Ok(())
}
