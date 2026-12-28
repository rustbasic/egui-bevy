use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
};

pub(super) fn app_directory(namespace: &str) -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let data = env::var_os("APPDATA")
        .or_else(|| env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let data =
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));

    let data = data.filter(|path| path.is_absolute()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "user data directory is unavailable",
        )
    })?;
    Ok(data.join("egui-bevy").join(namespace))
}

pub(super) struct FileStorage {
    directory: PathBuf,
    worker: Mutex<Option<Worker>>,
}

impl FileStorage {
    pub(super) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            worker: Mutex::new(None),
        }
    }

    pub(super) fn read(&self, key: String) -> io::Result<Option<String>> {
        let worker = self.lock_worker()?;
        let Some(active) = worker.as_ref() else {
            drop(worker);
            return read_value(&self.directory, &key);
        };
        let (reply, result) = mpsc::channel();
        active.send(Request::Read { key, reply })?;
        drop(worker);
        result.recv().map_err(|_| worker_stopped())?
    }

    pub(super) fn save(
        &self,
        key: String,
        serialize: impl FnOnce() -> io::Result<String> + Send + 'static,
    ) -> io::Result<()> {
        let mut worker = self.lock_worker()?;
        let request = Request::Save {
            key,
            serialize: Box::new(serialize),
        };
        if let Some(active) = worker.as_ref() {
            return active.send(request);
        }
        worker
            .insert(Worker::new(self.directory.clone())?)
            .send(request)
    }

    pub(super) fn flush(&self) -> io::Result<()> {
        let worker = self.lock_worker()?;
        let Some(active) = worker.as_ref() else {
            return Ok(());
        };
        let (reply, result) = mpsc::channel();
        active.send(Request::Flush(reply))?;
        drop(worker);
        result.recv().map_err(|_| worker_stopped())?
    }

    fn lock_worker(&self) -> io::Result<MutexGuard<'_, Option<Worker>>> {
        self.worker
            .lock()
            .map_err(|_| io::Error::other("could not access the EzStorage worker"))
    }
}

enum Request {
    Read {
        key: String,
        reply: mpsc::Sender<io::Result<Option<String>>>,
    },
    Save {
        key: String,
        serialize: Box<dyn FnOnce() -> io::Result<String> + Send>,
    },
    Flush(mpsc::Sender<io::Result<()>>),
}

struct Worker {
    sender: Option<mpsc::Sender<Request>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn new(directory: PathBuf) -> io::Result<Self> {
        let (sender, requests) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("egui-bevy-storage".into())
            .spawn(move || run_worker(directory, requests))?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }

    fn send(&self, request: Request) -> io::Result<()> {
        self.sender
            .as_ref()
            .ok_or_else(worker_stopped)?
            .send(request)
            .map_err(|_| worker_stopped())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the channel lets the worker finish draining its queue before it exits.
        drop(self.sender.take());
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
            && thread.join().is_err()
        {
            bevy::log::warn!("EzStorage worker panicked");
        }
    }
}

fn worker_stopped() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "EzStorage worker stopped")
}

fn run_worker(directory: PathBuf, requests: mpsc::Receiver<Request>) {
    let mut failure = None;
    for request in requests {
        match request {
            Request::Read { key, reply } => {
                let _ = reply.send(read_value(&directory, &key));
            }
            Request::Save { key, serialize } => {
                if let Err(error) =
                    serialize().and_then(|text| write_value(&directory, &key, &text))
                    && failure.is_none()
                {
                    failure = Some(io::Error::new(
                        error.kind(),
                        format!("saving {key}: {error}"),
                    ));
                }
            }
            Request::Flush(reply) => {
                let _ = reply.send(failure.take().map_or(Ok(()), Err));
            }
        }
    }
    if let Some(error) = failure {
        bevy::log::warn!("EzStorage could not save a value: {error}");
    }
}

fn read_value(directory: &Path, key: &str) -> io::Result<Option<String>> {
    match fs::read_to_string(directory.join(format!("{key}.ron"))) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write_value(directory: &Path, key: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(directory.join(format!("{key}.ron")))
        .map_err(|error| error.error)?;
    Ok(())
}
