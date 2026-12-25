use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static IMAGE_COUNTER: AtomicU64 = AtomicU64::new(1);

const IMAGE_EXTENSIONS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("webp", "image/webp"),
    ("pdf", "application/pdf"),
];

pub struct ImageRef {
    pub name: String,
    pub url: String,
    pub kind: &'static str,
}

pub fn store_image(
    root: &Path,
    bytes: &[u8],
    filename: &str,
    content_type: &str,
) -> Result<ImageRef, String> {
    let ext = extension_for(filename, content_type)
        .ok_or_else(|| "unsupported file type; use a PNG, JPEG, WebP, or PDF".to_string())?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let stem = format!(
        "img-{nanos}-{}",
        IMAGE_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let name = format!("{stem}.{ext}");
    let dir = root.join("images");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(&name), bytes).map_err(|error| error.to_string())?;

    Ok(ImageRef {
        name: name.clone(),
        url: format!("/api/invoice/image/{name}"),
        kind: if ext == "pdf" { "pdf" } else { "image" },
    })
}

pub fn load_image(root: &Path, id: &str) -> Option<(Vec<u8>, &'static str)> {
    let ext = validated_extension(id)?;
    let path = root.join("images").join(id);
    let bytes = std::fs::read(path).ok()?;
    let mime = mime_for(ext)?;
    Some((bytes, mime))
}

/// Best-effort removal of images older than `max_age_secs`, keeping `keep`
/// (the just-uploaded image) so a correction page that is still open keeps its source.
pub fn cleanup_images(root: &Path, keep: Option<&str>, max_age_secs: u64) {
    let dir = root.join("images");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let Some(cutoff) = SystemTime::now().checked_sub(Duration::from_secs(max_age_secs)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if keep.is_some_and(|keep| keep == name) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        if modified <= cutoff {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn extension_for(filename: &str, content_type: &str) -> Option<String> {
    let from_name = std::path::Path::new(filename)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase());
    if let Some(ext) = from_name {
        if whitelisted(&ext) {
            return Some(ext);
        }
    }
    match content_type {
        "image/png" => Some("png".into()),
        "image/jpeg" => Some("jpg".into()),
        "image/webp" => Some("webp".into()),
        "application/pdf" => Some("pdf".into()),
        _ => None,
    }
}

fn mime_for(ext: &str) -> Option<&'static str> {
    IMAGE_EXTENSIONS
        .iter()
        .find(|(candidate, _)| *candidate == ext)
        .map(|(_, mime)| *mime)
}

fn whitelisted(ext: &str) -> bool {
    mime_for(ext).is_some()
}

fn validated_extension(id: &str) -> Option<&str> {
    if id.is_empty()
        || id.starts_with('/')
        || id.starts_with('\\')
        || id.contains("..")
        || id.contains('/')
        || id.contains('\\')
    {
        return None;
    }
    let stem = id.strip_prefix("img-")?;
    let (stem, ext) = stem.rsplit_once('.')?;
    if stem.is_empty()
        || !stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    if whitelisted(ext) { Some(ext) } else { None }
}
