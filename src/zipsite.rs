//! A zipped site (the folder `ppg web build` writes) put in place of a project's one.
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Limits {
    pub files: usize,
    /// Of the files once inflated.
    pub bytes: u64,
}

pub const LIMITS: Limits = Limits { files: 200_000, bytes: 20 << 30 };

#[derive(Debug)]
pub enum Error {
    NotZip,
    Path,
    TooBig,
    NotSite,
    Io(std::io::Error),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

fn extract<R: Read + Seek>(zip: R, into: &Path, limits: Limits) -> Result<PathBuf, Error> {
    let mut archive = zip::ZipArchive::new(zip).map_err(|_| Error::NotZip)?;
    if archive.len() > limits.files {
        return Err(Error::TooBig);
    }
    let mut left = limits.bytes;
    for k in 0..archive.len() {
        let mut entry = archive.by_index(k).map_err(|_| Error::NotZip)?;
        if entry.is_symlink() {
            return Err(Error::Path);
        }
        // enclosed_name turns "/etc/x" into "etc/x": refused all the same, a site has no such names
        let Some(name) = entry.enclosed_name() else { return Err(Error::Path) };
        if entry.name().starts_with('/') || entry.name().contains('\\') {
            return Err(Error::Path);
        }
        // what macOS adds when it compresses a folder
        if name.starts_with("__MACOSX") {
            continue;
        }
        let path = into.join(name);
        if entry.is_dir() {
            std::fs::create_dir_all(path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::File::create(path)?;
        // the size a zip declares is not trusted: what is written is counted
        let written = std::io::copy(&mut (&mut entry).take(left + 1), &mut file)?;
        left = left.checked_sub(written).ok_or(Error::TooBig)?;
    }
    let mut root = into.to_path_buf();
    if !root.join("index.html").is_file() {
        let inside: Vec<_> = std::fs::read_dir(&root)?.collect::<Result<_, _>>()?;
        if inside.len() == 1 && inside[0].path().is_dir() {
            root = inside[0].path();
        }
    }
    if root.join("index.html").is_file() && root.join("site.json").is_file() {
        Ok(root)
    } else {
        Err(Error::NotSite)
    }
}

/// Unpack `zip` beside `dest` and only then put it there: a refused upload leaves the site as it was.
pub fn unpack<R: Read + Seek>(zip: R, dest: &Path, limits: Limits) -> Result<(), Error> {
    let parent = dest.parent().ok_or(Error::Path)?;
    std::fs::create_dir_all(parent)?;
    let work = tempfile::Builder::new().prefix(".upload-").tempdir_in(parent)?;
    let new = work.path().join("new");
    std::fs::create_dir(&new)?;
    let root = extract(zip, &new, limits)?;
    let old = work.path().join("old");
    if dest.exists() {
        std::fs::rename(dest, &old)?;
    }
    if let Err(e) = std::fs::rename(&root, dest) {
        if old.exists() {
            std::fs::rename(&old, dest)?;
        }
        return Err(e.into());
    }
    Ok(())
}
