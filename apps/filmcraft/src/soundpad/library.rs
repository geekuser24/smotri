//! Only return files inside configured roots. An entry restored from preferences
//! has the same trust level as a new query, including when it is a favorite.
use super::{Sound, Source, l};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

const LIMIT: usize = 50_000;
const PAGE: usize = 30;

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn matches(text: &str, terms: &[String]) -> bool {
    let title = text.to_lowercase();
    terms.iter().all(|term| title.contains(term))
}

pub(super) fn search(source: Source, query: &str, page: u32, folders: &[PathBuf], favorites: &[Sound]) -> Result<(Vec<Sound>, bool), String> {
    let terms = query.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
    let skip = (page.saturating_sub(1) as usize).saturating_mul(PAGE);
    let mut list = if source == Source::Local {
        scan(folders, &terms)?.into_values().skip(skip).take(PAGE + 1).collect::<Vec<_>>()
    } else {
        favorites
            .iter()
            .filter(|s| matches!(s.source, Source::Local | Source::Smotri | Source::Openverse) && matches(&s.title, &terms))
            .skip(skip)
            .take(PAGE + 1)
            .cloned()
            .collect()
    };
    let more = list.len() > PAGE;
    list.truncate(PAGE);
    Ok((list, more))
}

fn valid_file(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| filmcraft_media::AUDIO_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

fn canonical_root(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute() || root.symlink_metadata().ok()?.file_type().is_symlink() {
        return None;
    }
    root.canonicalize().ok().filter(|dir| dir.is_dir())
}

fn scan(folders: &[PathBuf], terms: &[String]) -> Result<BTreeMap<(String, String), Sound>, String> {
    let mut result = BTreeMap::new();
    let mut visited = HashSet::new();
    let mut scanned = 0usize;
    let mut available = false;
    for root in folders.iter().filter_map(|path| canonical_root(path)) {
        let mut pending = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = pending.pop() {
            if !visited.insert(dir.clone()) {
                continue;
            }
            let Ok(entries) = dir.read_dir() else { continue };
            available = true;
            for entry in entries {
                scanned = scanned.saturating_add(1);
                if scanned > LIMIT {
                    return Err(l("Больше 50 000 файлов. Выберите папку поменьше.", "Over 50,000 entries. Choose a smaller folder.").into());
                }
                let Ok(entry) = entry else { continue };
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_symlink() || entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Some(url) = path.to_str().filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control)) else { continue };
                if kind.is_dir() {
                    if depth < 24 {
                        pending.push((path, depth + 1))
                    }
                    continue;
                }
                if !kind.is_file() || !valid_file(&path) || !entry.metadata().is_ok_and(|m| (1..=super::MAX_BYTES).contains(&m.len())) {
                    continue;
                }
                let Ok(relative) = path.strip_prefix(&root) else { continue };
                let title = relative.with_extension("").to_string_lossy().replace(std::path::MAIN_SEPARATOR, " / ");
                if !matches(&title, terms) {
                    continue;
                }
                let id = digest(url.as_bytes());
                let credit = root.file_name().unwrap_or_default().to_string_lossy().chars().take(128).collect();
                result.insert(
                    (title.to_lowercase(), id.clone()),
                    Sound { source: Source::Local, id, url: url.into(), title: title.chars().take(200).collect(), credit },
                );
            }
        }
    }
    if !available {
        return Err(l("Добавьте доступную папку в настройках SoundPad.", "Add an accessible folder in SoundPad settings.").into());
    }
    Ok(result)
}

pub(super) fn resolve(sound: &Sound, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let path = Path::new(&sound.url);
    let error = l("Файл недоступен. Проверьте папки в настройках SoundPad.", "File unavailable. Check your SoundPad folders.");
    if !path.is_absolute() || !valid_file(path) || sound.id != digest(sound.url.as_bytes()) {
        return Err(error.into());
    }
    // Never open a path taken from saved JSON before matching a user-selected root.
    for root in roots.iter().filter_map(|root| canonical_root(root)) {
        let Ok(relative) = path.strip_prefix(&root) else { continue };
        if relative.components().count() > 25
            || relative.components().any(|c| !matches!(c, std::path::Component::Normal(s) if !s.to_string_lossy().starts_with('.')))
        {
            continue;
        }
        let mut candidate = root.clone();
        for part in relative {
            candidate.push(part);
            let meta = candidate.symlink_metadata().map_err(|_| error)?;
            if meta.file_type().is_symlink() {
                return Err(error.into());
            }
        }
        let real = candidate.canonicalize().map_err(|_| error)?;
        if real.starts_with(&root) && real == candidate && real.metadata().is_ok_and(|m| m.is_file() && (1..=super::MAX_BYTES).contains(&m.len())) {
            return Ok(real);
        }
    }
    Err(error.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_pages_offline_and_keeps_stale_favorites_removable() {
        let dir = tempfile::tempdir().unwrap();
        let roots = vec![dir.path().to_owned()];
        let sub = dir.path().join("Удары");
        std::fs::create_dir(&sub).unwrap();
        for n in 0..31 {
            std::fs::write(sub.join(format!("Knock{n:02}.WAV")), b"test").unwrap()
        }
        std::fs::write(sub.join("Knock.txt"), b"test").unwrap();
        std::fs::write(sub.join(".Knock.wav"), b"test").unwrap();
        let (first, more) = search(Source::Local, "knock уд", 1, &roots, &[]).unwrap();
        assert_eq!(first.len(), 30);
        assert!(more);
        assert!(resolve(&first[0], &roots).is_ok());
        let (last, more) = search(Source::Local, "", 2, &roots, &[]).unwrap();
        assert_eq!(last.len(), 1);
        assert!(!more);
        assert!(resolve(&last[0], &[]).is_err());
        assert_eq!(search(Source::Favorites, "30", 1, &[], &last).unwrap().0, last);
        assert!(search(Source::Local, "", 1, &[], &[]).is_err());
        assert!(search(Source::Favorites, "", u32::MAX, &[], &last).unwrap().0.is_empty());
    }
    #[test]
    fn cannot_read_an_outside_file_even_with_its_correct_id() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("allowed");
        std::fs::create_dir(&nested).unwrap();
        let path = dir.path().join("outside.mp3");
        std::fs::write(&path, b"test").unwrap();
        let file = |url: String| Sound { source: Source::Local, id: digest(url.as_bytes()), url, title: "test".into(), credit: String::new() };
        let roots = vec![nested.clone()];
        for name in [path.clone(), nested.join("../outside.mp3")] {
            assert!(resolve(&file(name.to_string_lossy().into()), &roots).is_err());
        }
        #[cfg(unix)]
        {
            let link = nested.canonicalize().unwrap().join("link.mp3");
            std::os::unix::fs::symlink(path, &link).unwrap();
            assert!(resolve(&file(link.to_string_lossy().into()), &roots).is_err());
            assert!(search(Source::Local, "", 1, &roots, &[]).unwrap().0.is_empty());
        }
    }
}
