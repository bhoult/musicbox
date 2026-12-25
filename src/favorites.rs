//! The favorites: songs kept to play again, a song's id a line in
//! ~/.local/share/musicbox/favorites.txt (the genre's name after it, to read
//! by). The first word of a line is its id; whatever else the file holds
//! (notes after an id, lines without one) is kept as it is. In the browser
//! the same lines are in the page's storage: handed in (`hand_in`) before
//! they load, and taken (`to_store`) to keep each time they change.

use std::path::PathBuf;

use crate::music::{self, SongId};

pub struct Favorites {
    path: PathBuf,
    lines: Vec<String>,
    /// why the file there could not be read: it is never written over then
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    broken: Option<String>,
}

/// The id a line keeps, if it keeps one.
fn id_of(line: &str) -> Option<SongId> {
    line.split_whitespace().next().and_then(SongId::parse)
}

impl Favorites {
    /// The favorites file (`MUSICBOX_FAVORITES`, else in musicbox's own
    /// directory), read; none yet if it is not there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load() -> Favorites {
        let path = std::env::var_os("MUSICBOX_FAVORITES").map_or_else(
            || {
                let home = std::env::var_os("HOME").map_or_else(|| ".".into(), PathBuf::from);
                home.join(".local/share/musicbox/favorites.txt")
            },
            PathBuf::from,
        );
        let mut f = Favorites { path, lines: Vec::new(), broken: None };
        f.read();
        f
    }

    /// The file read (as it was, where there is none).
    #[cfg(not(target_arch = "wasm32"))]
    fn read(&mut self) {
        self.broken = None;
        match std::fs::read_to_string(&self.path) {
            Ok(s) => self.lines = s.lines().map(str::to_string).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.broken = Some(format!("{}: {e}", self.path.display())),
        }
    }

    /// The favorites the page handed in.
    #[cfg(target_arch = "wasm32")]
    pub fn load() -> Favorites {
        let lines = web::KEPT.with(|k| k.borrow().lines().map(str::to_string).collect());
        Favorites { path: PathBuf::from("this browser"), lines, broken: None }
    }

    /// The songs kept, oldest first.
    pub fn ids(&self) -> Vec<SongId> {
        self.lines.iter().filter_map(|l| id_of(l)).collect()
    }

    /// Whether `id` is kept (the same id, as written).
    pub fn has(&self, id: &SongId) -> bool {
        let s = id.to_string();
        self.ids().iter().any(|k| k.to_string() == s)
    }

    /// `id` kept, or no longer if it was; whether it is kept now. The file
    /// is written at once (an error: where, and why).
    pub fn toggle(&mut self, id: &SongId) -> Result<bool, String> {
        let s = id.to_string();
        let kept = !self.has(id);
        // (as the file is now: another musicbox, or its owner, may have
        // written in it since)
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.read();
            if let Some(e) = &self.broken {
                return Err(e.clone());
            }
        }
        if !kept {
            self.lines.retain(|l| id_of(l).is_none_or(|k| k.to_string() != s));
        } else if !self.has(id) {
            self.lines.push(format!("{s}  {}", music::name(id.music).to_lowercase()));
        }
        self.save().map(|_| kept)
    }

    #[cfg(target_arch = "wasm32")]
    fn save(&self) -> Result<(), String> {
        let mut text = self.lines.join("\n");
        text.push('\n');
        web::TO_STORE.with(|t| *t.borrow_mut() = Some(text));
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save(&self) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", self.path.display());
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d).map_err(err)?;
        }
        let mut text = self.lines.join("\n");
        text.push('\n');
        let tmp = self.path.with_extension("txt.new");
        std::fs::write(&tmp, text).map_err(err)?;
        std::fs::rename(&tmp, &self.path).map_err(err)
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;

    thread_local! {
        /// the lines as the page's storage holds them, and as they are to be
        /// stored there (once they change)
        pub static KEPT: RefCell<String> = const { RefCell::new(String::new()) };
        pub static TO_STORE: RefCell<Option<String>> = const { RefCell::new(None) };
    }
}

/// The favorites as the page's storage holds them, before they load.
#[cfg(target_arch = "wasm32")]
pub fn hand_in(text: String) {
    web::KEPT.with(|k| *k.borrow_mut() = text);
}

/// The favorites to store, if they changed since last asked.
#[cfg(target_arch = "wasm32")]
pub fn to_store() -> Option<String> {
    web::TO_STORE.with(|t| t.borrow_mut().take())
}

/// The first song's id in `text`: a bare id, a link to the page playing one
/// (…/musicbox/#ska.2817.0.3), a command line with one (musicbox ska.2817.0.3).
pub fn song_in(text: &str) -> Option<SongId> {
    text.split(|c: char| c.is_whitespace() || "#/?&=\"'<>,;".contains(c)).find_map(SongId::parse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_id_is_found_however_it_was_copied() {
        let id = SongId::parse("celtic+ska.2817.0.2.180s.t").expect("an id");
        for text in [
            "celtic+ska.2817.0.2.180s.t",
            "  celtic+ska.2817.0.2.180s.t\n",
            "https://bhoult.github.io/musicbox/#celtic+ska.2817.0.2.180s.t",
            "musicbox celtic+ska.2817.0.2.180s.t --reverb 200",
            "\"celtic+ska.2817.0.2.180s.t\"",
        ] {
            assert_eq!(song_in(text), Some(id), "{text}");
        }
        assert_eq!(song_in("https://bhoult.github.io/musicbox/"), None);
        assert_eq!(song_in("ska"), None);
    }

    #[test]
    fn favorites_are_kept_and_let_go_and_the_rest_of_the_file_stays() {
        let dir = std::env::temp_dir().join(format!("musicbox-fav-{}", std::process::id()));
        let path = dir.join("favorites.txt");
        std::fs::create_dir_all(&dir).expect("a directory");
        std::fs::write(&path, "# mine\nska.2817.0.3  the one with the trumpets\n").expect("written");
        let mut f = Favorites { path: path.clone(), lines: Vec::new(), broken: None };
        f.lines = std::fs::read_to_string(&path).expect("read").lines().map(str::to_string).collect();
        let (ska, celtic) = (SongId::parse("ska.2817.0.3").expect("id"), SongId::parse("celtic.7.0.1").expect("id"));
        assert!(f.has(&ska) && !f.has(&celtic));
        assert_eq!(f.toggle(&celtic), Ok(true));
        assert_eq!(f.toggle(&ska), Ok(false));
        assert_eq!(f.ids(), [celtic]);
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "# mine\nceltic.7.0.1  celtic\n");
        std::fs::remove_file(&path).expect("removed");
        std::fs::remove_dir(&dir).expect("removed");
    }

    #[test]
    fn a_file_it_cannot_read_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("musicbox-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("favorites.txt");
        let was = b"ska.1.0.1  the caf\xe9 one\n";
        std::fs::write(&path, was).expect("written");
        let mut f = Favorites { path: path.clone(), lines: Vec::new(), broken: None };
        let id = SongId::parse("celtic.2.0.1").expect("an id");
        assert!(f.toggle(&id).is_err());
        assert_eq!(std::fs::read(&path).expect("read"), was);
        // one that another musicbox has written in since: both kept
        std::fs::write(&path, "ska.1.0.1  ska\n").expect("written");
        assert_eq!(f.toggle(&id), Ok(true));
        let now = std::fs::read_to_string(&path).expect("read");
        assert!(now.contains("ska.1.0.1") && now.contains("celtic.2.0.1"), "{now}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
