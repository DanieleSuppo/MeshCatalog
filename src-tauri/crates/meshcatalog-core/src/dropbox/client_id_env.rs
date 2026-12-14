use std::{fs, path::Path};

pub(crate) const KEY: &str = "MESHCATALOG_DROPBOX_CLIENT_ID";

pub(crate) fn read_key(path: &Path) -> Option<String> {
    let contents = fs::read_to_string(path).ok()?;
    contents
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| {
            let line = line.trim();
            let assignment = line.strip_prefix("export ").unwrap_or(line);
            let (key, value) = assignment.split_once('=')?;
            if key.trim() != KEY {
                return None;
            }
            let value = value.trim();
            let value = ['\'', '"']
                .into_iter()
                .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
                .unwrap_or(value)
                .trim();
            (!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_owned())
        })
}
