/// Split a downloader path without depending on the host operating system.
///
/// qBittorrent may return either slash style, so the runtime deliberately
/// treats both separators identically.
pub fn path_parts(value: &str) -> Vec<String> {
    value
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Parse the season prefix used by the original path helper.
pub fn parse_season_component(value: &str) -> Option<i64> {
    let number = if let Some(rest) = value.strip_prefix("Season ") {
        leading_digits(rest)
    } else if let Some(rest) = value.strip_prefix("season ") {
        leading_digits(rest)
    } else if let Some(rest) = value.strip_prefix('S') {
        leading_digits(rest)
    } else {
        ""
    };

    (!number.is_empty()).then(|| number.parse().ok()).flatten()
}

pub fn leading_digits(value: &str) -> &str {
    let end = value
        .char_indices()
        .take_while(|(_, character)| character.is_ascii_digit())
        .map(|(index, character)| index + character.len_utf8())
        .last()
        .unwrap_or(0);
    &value[..end]
}

pub fn file_depth(value: &str) -> usize {
    let mut depth = path_parts(value).len();
    if value.starts_with('/') {
        depth += 1;
    }
    depth
}

/// Extract the final non-root, non-season component as the Bangumi name.
pub fn path_to_bangumi(save_path: &str, download_path: &str) -> (String, i64) {
    let save_parts = path_parts(save_path);
    let download_parts = path_parts(download_path);
    let mut bangumi_name = String::new();
    let mut season = 1_i64;

    for part in save_parts {
        if let Some(value) = parse_season_component(&part) {
            season = value;
        } else if !download_parts.iter().any(|root| root == &part) {
            bangumi_name = part;
        }
    }

    (bangumi_name, season)
}
