#[cfg(test)]
use std::error::Error;
#[cfg(test)]
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloaderConfig {
    pub path: String,
}

impl DownloaderConfig {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BangumiManageConfig {
    pub group_tag: bool,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bangumi {
    pub official_title: String,
    pub year: Option<String>,
    pub season: i64,
    pub group_name: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BangumiUpdate {
    pub official_title: String,
    pub year: Option<String>,
    pub season: i64,
}

/// `_gen_save_path` 实际只需要这三个字段，因此不要求
/// Bangumi 与 BangumiUpdate 拥有完全相同的数据结构。
#[cfg(test)]
pub trait SavePathData {
    fn official_title(&self) -> &str;
    fn year(&self) -> Option<&str>;
    fn season(&self) -> i64;
}

#[cfg(test)]
impl SavePathData for Bangumi {
    fn official_title(&self) -> &str {
        &self.official_title
    }

    fn year(&self) -> Option<&str> {
        self.year.as_deref()
    }

    fn season(&self) -> i64 {
        self.season
    }
}

#[cfg(test)]
impl SavePathData for BangumiUpdate {
    fn official_title(&self) -> &str {
        &self.official_title
    }

    fn year(&self) -> Option<&str> {
        self.year.as_deref()
    }

    fn season(&self) -> i64 {
        self.season
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorrentPathError {
    /// Python 的 int 没有固定宽度；Rust 使用 i64，因此极端大的季度编号需要显式报错。
    SeasonOutOfRange { component: String },
}

#[cfg(test)]
impl fmt::Display for TorrentPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SeasonOutOfRange { component } => {
                write!(
                    f,
                    "season number is out of range in path component: {component}"
                )
            }
        }
    }
}

#[cfg(test)]
impl Error for TorrentPathError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrentPath {
    downloader: DownloaderConfig,
    bangumi_manage: BangumiManageConfig,
}

impl TorrentPath {
    pub fn new(downloader: DownloaderConfig, bangumi_manage: BangumiManageConfig) -> Self {
        Self {
            downloader,
            bangumi_manage,
        }
    }

    /// 对应 Python `check_files`。
    ///
    /// Rust 版本直接接收文件名迭代器，而不是绑定某个下载器 SDK 的
    /// `info.files[*].name` 类型，这样 qBittorrent 等调用方只需要传入文件名即可。
    #[cfg(test)]
    pub fn check_files<I, S>(files: I) -> (Vec<String>, Vec<String>)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut media_list = Vec::new();
        let mut subtitle_list = Vec::new();

        for file in files {
            let file_name = file.as_ref();

            match suffix(file_name).map(str::to_ascii_lowercase).as_deref() {
                Some(".mp4") | Some(".mkv") => {
                    media_list.push(file_name.to_owned());
                }
                Some(".ass") | Some(".srt") => {
                    subtitle_list.push(file_name.to_owned());
                }
                _ => {}
            }
        }

        (media_list, subtitle_list)
    }

    /// 对应 Python `_path_to_bangumi`。
    ///
    /// 保留原算法：
    /// - season 默认为 1；
    /// - 匹配 `S\d+`、`Season \d+`、`season \d+`；
    /// - 匹配为前缀匹配，因此 `S03E04` 仍解析为第三季；
    /// - 非下载根目录组件、且非季度组件中的最后一个组件作为番剧名。
    #[cfg(test)]
    pub fn path_to_bangumi(
        &self,
        save_path: impl AsRef<str>,
    ) -> Result<(String, i64), TorrentPathError> {
        let save_parts = path_parts(save_path.as_ref());
        let download_parts = path_parts(&self.downloader.path);

        let mut bangumi_name = String::new();
        let mut season = 1_i64;

        for part in save_parts {
            if let Some(parsed_season) = parse_season_component(&part)? {
                season = parsed_season;
            } else if !download_parts
                .iter()
                .any(|download_part| download_part == &part)
            {
                bangumi_name = part;
            }
        }

        Ok((bangumi_name, season))
    }

    /// 对应 Python `_file_depth`。
    #[cfg(test)]
    pub fn file_depth(&self, file_path: impl AsRef<str>) -> usize {
        path_parts(file_path.as_ref()).len()
    }

    /// 对应 Python `_join_path`。
    pub fn join_paths<I, S>(&self, args: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        join_unix(args)
    }

    #[cfg(test)]
    pub fn is_ep(&self, file_path: impl AsRef<str>) -> bool {
        self.file_depth(file_path) <= 2
    }

    /// 对应 Python `_gen_save_path`。
    #[cfg(test)]
    pub fn gen_save_path<T>(&self, data: &T) -> String
    where
        T: SavePathData + ?Sized,
    {
        // Python 中 Optional[str] 使用 truthiness 判断，因此 Some("")
        // 应与 None 一样，不生成 "(year)"。
        let folder = match data.year().filter(|year| !year.is_empty()) {
            Some(year) => {
                format!("{} ({year})", data.official_title())
            }
            None => data.official_title().to_owned(),
        };

        let season_folder = format!("Season {}", data.season());

        self.join_path([
            self.downloader.path.as_str(),
            folder.as_str(),
            season_folder.as_str(),
        ])
    }

    /// 对应 Python `_rule_name`。
    #[cfg(test)]
    pub fn rule_name(&self, data: &Bangumi) -> String {
        if self.bangumi_manage.group_tag {
            // Python:
            // f"[{data.group_name}] ..."
            // 当 group_name == None 时实际会输出 "[None]"。
            let group_name = data.group_name.as_deref().unwrap_or("None");

            format!("[{group_name}] {} S{}", data.official_title, data.season)
        } else {
            format!("{} S{}", data.official_title, data.season)
        }
    }

    /// 对应 Python `_join_path`。
    ///
    /// 不直接依赖当前运行系统的 `std::path::Path`，保持下载器路径格式稳定。
    #[cfg(test)]
    pub fn join_path<I, S>(&self, args: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        join_unix(args)
    }
}

#[cfg(test)]
fn suffix(path: &str) -> Option<&str> {
    // 对媒体文件筛选而言，同时识别 / 和 \ 可以避免测试宿主系统
    // 影响 torrent 内部路径的扩展名判断。
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dot = name.rfind('.')?;

    // pathlib 对 ".mkv" 这种只有一个前导点的文件名不认为其拥有 ".mkv" suffix；
    // "foo." 也没有有效 suffix。
    if dot == 0 || dot + 1 == name.len() {
        None
    } else {
        Some(&name[dot..])
    }
}

#[cfg(test)]
fn parse_season_component(part: &str) -> Result<Option<i64>, TorrentPathError> {
    // 精确模拟 Python:
    //
    // re.match(r"S\d+|[Ss]eason \d+", part)
    //
    // 注意：
    // - S01 接受；
    // - s01 不接受；
    // - Season 1 / season 1 接受；
    // - S01E02 因 re.match 非整串匹配，也接受。
    let digits = if let Some(rest) = part.strip_prefix("Season ") {
        take_leading_digits(rest)
    } else if let Some(rest) = part.strip_prefix("season ") {
        take_leading_digits(rest)
    } else if let Some(rest) = part.strip_prefix('S') {
        take_leading_digits(rest)
    } else {
        ""
    };

    if digits.is_empty() {
        return Ok(None);
    }

    digits
        .parse::<i64>()
        .map(Some)
        .map_err(|_| TorrentPathError::SeasonOutOfRange {
            component: part.to_owned(),
        })
}

#[cfg(test)]
fn take_leading_digits(value: &str) -> &str {
    let end = value
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit())
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0);

    &value[..end]
}

#[cfg(test)]
fn path_parts(path: &str) -> Vec<String> {
    unix_parts(path)
}

#[cfg(test)]
fn unix_parts(path: &str) -> Vec<String> {
    let mut parts = Vec::new();

    // PurePosixPath 保留恰好两个开头斜杠为 "//" anchor，
    // 三个及以上则折叠为 "/"。
    let root = if path.starts_with("//") && !path.starts_with("///") {
        Some("//")
    } else if path.starts_with('/') {
        Some("/")
    } else {
        None
    };

    if let Some(root) = root {
        parts.push(root.to_owned());
    }

    parts.extend(
        path.split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(str::to_owned),
    );

    parts
}

fn join_unix<I, S>(args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut root: Option<String> = None;
    let mut parts = Vec::<String>::new();

    for arg in args {
        let raw = arg.as_ref();

        if raw.is_empty() {
            continue;
        }

        let arg_root = if raw.starts_with("//") && !raw.starts_with("///") {
            Some("//")
        } else if raw.starts_with('/') {
            Some("/")
        } else {
            None
        };

        let arg_parts = raw
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .map(str::to_owned);

        // pathlib 中后续 absolute path 会替换之前的路径。
        if let Some(arg_root) = arg_root {
            root = Some(arg_root.to_owned());
            parts.clear();
        }

        parts.extend(arg_parts);
    }

    match (root, parts.is_empty()) {
        (Some(root), true) => root,
        (Some(root), false) => {
            format!("{root}{}", parts.join("/"))
        }
        (None, true) => ".".to_owned(),
        (None, false) => parts.join("/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(root: &str) -> TorrentPath {
        TorrentPath::new(DownloaderConfig::new(root), BangumiManageConfig::default())
    }

    #[test]
    fn season_parser_preserves_python_case_and_prefix_rules() {
        let path = path("/downloads/Bangumi");

        assert_eq!(
            path.path_to_bangumi("/downloads/Bangumi/Show/S01E02"),
            Ok(("Show".to_owned(), 1))
        );
        assert_eq!(
            path.path_to_bangumi("/downloads/Bangumi/Show/s01"),
            Ok(("s01".to_owned(), 1))
        );
    }
}
