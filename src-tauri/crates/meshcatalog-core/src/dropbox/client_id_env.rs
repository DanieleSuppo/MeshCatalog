use std::{fs, path::Path};

pub(crate) const KEY: &str = "MESHCATALOG_DROPBOX_CLIENT_ID";

// A key-looking line inside another variable's quoted value is not an assignment.
fn closes_quote(line: &str, quote: char) -> bool {
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == quote {
            return true;
        }
    }
    false
}

pub(crate) fn read_key(path: &Path) -> Option<String> {
    let contents = fs::read_to_string(path).ok()?;
    let mut lines = contents.trim_start_matches('\u{feff}').lines();
    let mut found = None;
    while let Some(line) = lines.next() {
        let line = line.trim();
        let assignment = line
            .strip_prefix("export")
            .filter(|s| s.starts_with([' ', '\t']))
            .unwrap_or(line);
        let Some((key, raw)) = assignment.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let raw = raw.trim();
        if key != KEY {
            if !key
                .chars()
                .all(|c| c.is_alphanumeric() || "_.-".contains(c))
            {
                continue;
            }
            if let Some(quote @ ('\'' | '"' | '`')) = raw.chars().next() {
                if !closes_quote(&raw[1..], quote) {
                    lines.by_ref().find(|line| closes_quote(line, quote))?;
                }
            }
            continue;
        }
        let value = match raw.chars().next() {
            Some(quote @ ('\'' | '"')) => {
                let (value, rest) = raw[1..].split_once(quote)?;
                if !rest.trim().is_empty() && !rest.trim_start().starts_with('#') {
                    return None;
                }
                value.trim()
            }
            _ => {
                let bare = raw.split('#').next()?.trim();
                if bare.contains(['\'', '"', '`']) {
                    return None;
                }
                bare
            }
        };
        if value.is_empty() || value.chars().any(char::is_control) || found.is_some() {
            return None;
        }
        found = Some(value.to_owned());
    }
    found
}
