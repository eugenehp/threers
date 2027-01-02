//! What is dragged out, copied or shared, in the forms others ask for it in.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use super::{app, bus, draw, lock, ui, Does};
use crate::desktop::Item;

pub(in super::super) struct Payload {
    items: Vec<Item>,
    /// Written once, and only if they are asked for.
    files: OnceLock<Vec<PathBuf>>,
}

const TEXT: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];
const URIS: &str = "text/uri-list";

impl Payload {
    pub(in super::super) fn new(items: Vec<Item>) -> Arc<Self> {
        Arc::new(Self {
            items,
            files: OnceLock::new(),
        })
    }
    pub(in super::super) fn text(text: &str) -> Arc<Self> {
        Self::new(vec![Item::Text(text.into())])
    }

    fn has_files(&self) -> bool {
        let file = |i: &Item| matches!(i, Item::File(_) | Item::Url(_) | Item::Promise { .. });
        self.items.iter().any(file)
    }
    fn words(&self) -> String {
        let all = self.items.iter().filter_map(|i| match i {
            Item::Text(t) | Item::Url(t) => Some(t.as_str()),
            _ => None,
        });
        all.collect::<Vec<_>>().join("\n")
    }

    /// The best first.
    pub(in super::super) fn kinds(&self) -> Vec<&'static str> {
        let mut all = Vec::new();
        if self.has_files() {
            all.push(URIS);
        }
        if self.items.iter().any(|i| matches!(i, Item::Image(_))) {
            all.push("image/png");
        }
        if !self.words().is_empty() {
            all.extend(TEXT);
        }
        all
    }

    /// Files, those promised among them: into a folder of the session's, for
    /// what takes them to copy from.
    fn files(&self) -> &[PathBuf] {
        self.files.get_or_init(|| {
            static NEXT: Mutex<u32> = Mutex::new(0);
            let n = {
                let mut n = lock(&NEXT);
                *n += 1;
                *n
            };
            let base =
                std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
            let dir = base.join(format!("threers-{}-{n}", std::process::id()));
            let one = |i: &Item| match i {
                Item::File(p) => Some(p.clone()),
                Item::Promise { name, write } => {
                    // Its name, and not a way out of the folder.
                    let to = dir.join(std::path::Path::new(name).file_name()?);
                    let done = std::fs::create_dir_all(&dir).and_then(|()| write(&to));
                    if let Err(e) = done {
                        log::warn!("{name}: {e}");
                        return None;
                    }
                    Some(to)
                }
                _ => None,
            };
            self.items.iter().filter_map(one).collect()
        })
    }

    /// May take its time, where a file is written first.
    pub(in super::super) fn data(&self, kind: &str) -> Vec<u8> {
        match kind {
            URIS => {
                let files = self.files().iter().map(|p| app::url(p));
                let urls = self.items.iter().filter_map(|i| match i {
                    Item::Url(u) => Some(u.clone()),
                    _ => None,
                });
                files
                    .chain(urls)
                    .map(|u| u + "\r\n")
                    .collect::<String>()
                    .into()
            }
            "image/png" => {
                let image = self.items.iter().find_map(|i| match i {
                    Item::Image(i) => draw::picture(i, 1024),
                    _ => None,
                });
                image.map_or_else(Vec::new, |p| p.png())
            }
            _ => self.words().into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum By {
    Copy,
    Mail,
    Show,
}
static SHARED: Mutex<Option<Arc<Payload>>> = Mutex::new(None);

/// What can be done with it, as a menu: the desktops have none of their own.
pub(in super::super) fn share(items: Vec<Item>) -> Vec<ui::Line> {
    let p = Payload::new(items);
    let files = p.has_files();
    *lock(&SHARED) = Some(p);
    let line = |t: &str, by, icon| ui::Line::does(t, Does::Share(by), icon);
    let mut all = vec![
        line("Copy", By::Copy, "doc.on.doc"),
        line("E-mail…", By::Mail, "envelope"),
    ];
    if files {
        all.push(line("Show in Files", By::Show, "folder"));
    }
    all
}

pub(super) fn shared(by: By) {
    let Some(p) = lock(&SHARED).clone() else {
        return;
    };
    if by == By::Copy {
        return super::super::copy(p);
    }
    // A promise is written by it, in its own time.
    std::thread::spawn(move || match by {
        By::Mail => {
            let mut c = std::process::Command::new("xdg-email");
            let words = p.words();
            if !words.is_empty() {
                c.args(["--body", &words]);
            }
            for f in p.files() {
                c.arg("--attach").arg(f);
            }
            if let Err(e) = c.arg("").status() {
                log::warn!("xdg-email: {e}");
            }
        }
        _ => {
            let to = bus::Target {
                name: "org.freedesktop.FileManager1",
                path: "/org/freedesktop/FileManager1",
                interface: "org.freedesktop.FileManager1",
            };
            let urls: Vec<_> = p.files().iter().map(|f| app::url(f)).collect();
            if let Some(bus) = bus::Bus::session() {
                bus.call(to, "ShowItems", vec![bus::strings(urls), "".into()], |r| {
                    if let Err(e) = r {
                        log::warn!("no file manager: {e}");
                    }
                });
            }
        }
    });
}

/// The fonts there are, as a menu.
pub(in super::super) fn fonts(now: &str, size: f64) -> Vec<ui::Line> {
    let out = std::process::Command::new("fc-list")
        .args([":", "family"])
        .output();
    let out = out.map_or_else(|_| Vec::new(), |o| o.stdout);
    let text = String::from_utf8_lossy(&out);
    let mut all: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split(',').next())
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    all.sort_unstable_by_key(|f| f.to_lowercase());
    all.dedup();
    let one = |f: &&str| ui::Line::does(f, Does::Font((*f).into(), size), "").tick(*f == now);
    all.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_promise_is_written_when_asked_for() {
        let count = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let n = count.clone();
        let p = Payload::new(vec![
            Item::promise("../a part.stl", move |to| {
                n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                std::fs::write(to, b"solid")
            }),
            Item::Text("words".into()),
        ]);
        assert_eq!(p.kinds()[0], URIS);
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 0);
        let uris = p.data(URIS);
        assert_eq!(uris, p.data(URIS));
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1);
        let files = super::super::super::super::uris::files(&uris);
        assert!(files[0].ends_with("a part.stl"));
        assert_eq!(std::fs::read(&files[0]).unwrap(), b"solid");
        assert_eq!(p.data("text/plain"), b"words");
        let _ = std::fs::remove_dir_all(files[0].parent().unwrap());
    }
}
