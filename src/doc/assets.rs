//! Images that come into a document from outside (pasted, dropped, picked)
//! go where the document's site serves them ([`ImageTarget`]): an `assets`
//! folder next to it outside a site, linked relatively. An image already
//! where the link can reach is linked where it is.

use std::{
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::blog::ImageTarget;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif"];

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.iter().any(|i| i.eq_ignore_ascii_case(e)))
}

/// The path a `file://` URL names.
pub fn path_of_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file://host/path`: only the local host's are files here.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = rest.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8(out).ok()?;
    // `file:///C:/notes/a.png` names `C:/notes/a.png` on Windows.
    let drive = path.len() > 2 && path.as_bytes()[2] == b':' && path.as_bytes()[1].is_ascii_alphabetic();
    if cfg!(windows) && drive {
        return Some(PathBuf::from(&path[1..]));
    }
    Some(PathBuf::from(path))
}

/// A file name that keeps letters, digits, `-`, `_` and `.`, with spaces
/// as `-`, so the link needs no escaping.
fn clean(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    cleaned.trim_matches('.').to_owned()
}

/// `name` in `dir`, or `name-2`, `name-3`… when that is taken.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    (1..)
        .map(|n| if n == 1 { dir.join(name) } else { dir.join(format!("{stem}-{n}{ext}")) })
        .find(|p| !p.exists())
        .expect("some name is free")
}

/// The link to `path`, which is in the target's folder.
fn link(target: &ImageTarget, path: &Path) -> io::Result<String> {
    target.link(path).ok_or_else(|| io::Error::other(format!("{} is outside {}", path.display(), target.base.display())))
}

/// Writes `bytes` (an image pasted as data, named `name`, of type `mime`)
/// into the target's folder; the link to it.
pub fn store(target: &ImageTarget, name: &str, mime: &str, bytes: &[u8]) -> io::Result<String> {
    let mut name = clean(name);
    // A screenshot comes as `image.png`: give it a name of its own.
    if name.is_empty() || name.starts_with("image.") || !name.contains('.') {
        let ext = mime.strip_prefix("image/").map(|e| if e == "jpeg" { "jpg" } else { e }).unwrap_or("png");
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        name = format!("pasted-{secs}.{}", clean(ext));
    }
    std::fs::create_dir_all(&target.dir)?;
    let path = free_name(&target.dir, &name);
    crate::doc::disk::write_atomic(&path, bytes)?;
    link(target, &path)
}

/// Links the image file `source`: where it is when the target's links can
/// reach it (under the document's folder, or the folder a site serves),
/// else copied into the target's folder.
pub fn bring_in(target: &ImageTarget, source: &Path) -> io::Result<String> {
    let source = std::path::absolute(source)?;
    if source.starts_with(&target.base) {
        return link(target, &source);
    }
    let name = source.file_name().map(|n| clean(&n.to_string_lossy())).filter(|n| !n.is_empty()).unwrap_or_else(|| "image.png".into());
    std::fs::create_dir_all(&target.dir)?;
    let path = free_name(&target.dir, &name);
    std::fs::copy(&source, &path)?;
    link(target, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_names() {
        assert_eq!(path_of_url("file:///tmp/a%20b.png"), Some(PathBuf::from("/tmp/a b.png")));
        assert_eq!(path_of_url("https://x/y.png"), None);
        assert_eq!(clean("My Screen shot (1).PNG"), "My-Screen-shot-1.PNG");
        assert!(is_image(Path::new("a.JPG")) && !is_image(Path::new("a.md")));
    }

    #[test]
    fn images_land_in_assets_under_free_names() {
        let dir = std::env::temp_dir().join(format!("marknext-assets-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let target = ImageTarget::beside(&dir.join("note.md"));
        let first = store(&target, "cat photo.png", "image/png", b"x").unwrap();
        let second = store(&target, "cat photo.png", "image/png", b"y").unwrap();
        assert_eq!((first.as_str(), second.as_str()), ("assets/cat-photo.png", "assets/cat-photo-2.png"));
        assert!(store(&target, "image.png", "image/png", b"z").unwrap().starts_with("assets/pasted-"));
        std::fs::write(dir.join("sub/here.png"), b"h").unwrap();
        assert_eq!(bring_in(&target, &dir.join("sub/here.png")).unwrap(), "sub/here.png");
        let outside = std::env::temp_dir().join(format!("marknext-outside-{}.png", std::process::id()));
        std::fs::write(&outside, b"o").unwrap();
        let linked = bring_in(&target, &outside).unwrap();
        assert!(linked.starts_with("assets/marknext-outside-") && dir.join(&linked).is_file());
        // A site's root-served folder: copied there, linked from the root.
        let served = ImageTarget { dir: dir.join("static/images/post"), base: dir.join("static"), prefix: "/".into() };
        let linked = bring_in(&served, &outside).unwrap();
        assert!(linked.starts_with("/images/post/marknext-outside-"), "{linked}");
        assert!(dir.join("static").join(linked.trim_start_matches('/')).is_file());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_file(outside).unwrap();
    }
}
