use crate::module::downloader::path::{
    Bangumi, BangumiManageConfig, BangumiUpdate, DownloaderConfig, TorrentPath, TorrentPathError,
};

fn unix_path(group_tag: bool) -> TorrentPath {
    TorrentPath::new(
        DownloaderConfig::new("Downloads/Bangumi"),
        BangumiManageConfig { group_tag },
    )
}

fn bangumi() -> Bangumi {
    Bangumi {
        official_title: "Kono Subarashii Sekai ni Shukufuku wo!".to_owned(),
        year: Some("2016".to_owned()),
        season: 2,
        group_name: Some("ANi".to_owned()),
    }
}

#[test]
fn test_path_to_bangumi_unix_original_case() {
    let parser = unix_path(false);

    let path = "Downloads/Bangumi/Kono Subarashii Sekai ni Shukufuku wo!/Season 2/";

    let (bangumi_name, season) = parser.path_to_bangumi(path).unwrap();

    assert_eq!(bangumi_name, "Kono Subarashii Sekai ni Shukufuku wo!");
    assert_eq!(season, 2);
}

#[test]
fn test_path_to_bangumi_s01() {
    let parser = unix_path(false);

    let (name, season) = parser
        .path_to_bangumi("Downloads/Bangumi/Example/S01")
        .unwrap();

    assert_eq!(name, "Example");
    assert_eq!(season, 1);
}

#[test]
fn test_path_to_bangumi_season_n() {
    let parser = unix_path(false);

    let (name, season) = parser
        .path_to_bangumi("Downloads/Bangumi/Example/Season 12")
        .unwrap();

    assert_eq!(name, "Example");
    assert_eq!(season, 12);
}

#[test]
fn test_path_to_bangumi_lowercase_season() {
    let parser = unix_path(false);

    let (name, season) = parser
        .path_to_bangumi("Downloads/Bangumi/Example/season 7")
        .unwrap();

    assert_eq!(name, "Example");
    assert_eq!(season, 7);
}

#[test]
fn test_lowercase_short_s_is_not_a_season_marker() {
    let parser = unix_path(false);

    let (name, season) = parser
        .path_to_bangumi("Downloads/Bangumi/Example/s02")
        .unwrap();

    // 与 Python r"S\d+|[Ss]eason \d+" 一致：
    // "s02" 不匹配季度，因此被视为普通路径组件，
    // 并成为最后一个 bangumi_name。
    assert_eq!(name, "s02");
    assert_eq!(season, 1);
}

#[test]
fn test_path_to_bangumi_keeps_python_prefix_matching() {
    let parser = unix_path(false);

    let (name, season) = parser
        .path_to_bangumi("Downloads/Bangumi/Example/S03E04")
        .unwrap();

    // Python re.match 没有 `$`，所以会解析前缀 S03。
    assert_eq!(name, "Example");
    assert_eq!(season, 3);
}

#[test]
fn test_path_to_bangumi_reports_season_overflow() {
    let parser = unix_path(false);

    let path = format!("Downloads/Bangumi/Example/S{}", "9".repeat(64));

    let error = parser.path_to_bangumi(path).unwrap_err();

    assert!(matches!(error, TorrentPathError::SeasonOutOfRange { .. }));
}

#[test]
fn test_check_files_supported_suffixes_are_case_insensitive() {
    let files = [
        "episode01.MKV",
        "episode02.mP4",
        "subtitle01.Ass",
        "subtitle02.SRT",
        "cover.JPG",
        ".mkv",
        "README",
    ];

    let (media, subtitles) = TorrentPath::check_files(files);

    assert_eq!(media, vec!["episode01.MKV", "episode02.mP4",]);

    assert_eq!(subtitles, vec!["subtitle01.Ass", "subtitle02.SRT",]);
}

#[test]
fn test_check_files_with_nested_torrent_paths() {
    let files = [
        "Example/episode01.MKV",
        r"Example\episode02.mp4",
        "Example/subtitles/episode01.ASS",
        "Example/cover.png",
    ];

    let (media, subtitles) = TorrentPath::check_files(files);

    assert_eq!(
        media,
        vec!["Example/episode01.MKV", r"Example\episode02.mp4",]
    );

    assert_eq!(subtitles, vec!["Example/subtitles/episode01.ASS"]);
}

#[test]
fn test_file_depth_and_is_ep_unix() {
    let parser = unix_path(false);

    assert_eq!(parser.file_depth("episode.mkv"), 1);
    assert_eq!(parser.file_depth("folder/episode.mkv"), 2);
    assert_eq!(parser.file_depth("folder/nested/episode.mkv"), 3);

    assert!(parser.is_ep("episode.mkv"));
    assert!(parser.is_ep("folder/episode.mkv"));
    assert!(!parser.is_ep("folder/nested/episode.mkv"));
}

#[test]
fn test_file_depth_unix_absolute_path_counts_root() {
    let parser = TorrentPath::new(
        DownloaderConfig::new("/downloads/Bangumi"),
        BangumiManageConfig::default(),
    );

    assert_eq!(parser.file_depth("/folder/episode.mkv"), 3);
}

#[test]
fn test_gen_save_path_for_bangumi() {
    let parser = unix_path(false);
    let data = bangumi();

    assert_eq!(
        parser.gen_save_path(&data),
        concat!(
            "Downloads/Bangumi/",
            "Kono Subarashii Sekai ni Shukufuku wo! (2016)",
            "/Season 2"
        )
    );
}

#[test]
fn test_gen_save_path_for_bangumi_update() {
    let parser = unix_path(false);

    let update = BangumiUpdate {
        official_title: "Example".to_owned(),
        year: None,
        season: 3,
    };

    assert_eq!(
        parser.gen_save_path(&update),
        "Downloads/Bangumi/Example/Season 3"
    );
}

#[test]
fn test_gen_save_path_empty_year_matches_python_truthiness() {
    let parser = unix_path(false);

    let update = BangumiUpdate {
        official_title: "Example".to_owned(),
        year: Some(String::new()),
        season: 1,
    };

    assert_eq!(
        parser.gen_save_path(&update),
        "Downloads/Bangumi/Example/Season 1"
    );
}

#[test]
fn test_rule_name_without_group_tag() {
    let data = bangumi();

    assert_eq!(
        unix_path(false).rule_name(&data),
        "Kono Subarashii Sekai ni Shukufuku wo! S2"
    );
}

#[test]
fn test_rule_name_with_group_tag() {
    let data = bangumi();

    assert_eq!(
        unix_path(true).rule_name(&data),
        "[ANi] Kono Subarashii Sekai ni Shukufuku wo! S2"
    );
}

#[test]
fn test_rule_name_missing_group_matches_python_none() {
    let mut data = bangumi();
    data.group_name = None;

    assert_eq!(
        unix_path(true).rule_name(&data),
        "[None] Kono Subarashii Sekai ni Shukufuku wo! S2"
    );
}

#[test]
fn test_rule_name_empty_group_matches_python_empty_string() {
    let mut data = bangumi();
    data.group_name = Some(String::new());

    assert_eq!(
        unix_path(true).rule_name(&data),
        "[] Kono Subarashii Sekai ni Shukufuku wo! S2"
    );
}

#[test]
fn test_join_path_unix() {
    let parser = unix_path(false);

    assert_eq!(
        parser.join_path(["/downloads/Bangumi", "Example", "Season 1",]),
        "/downloads/Bangumi/Example/Season 1"
    );
}

#[test]
fn test_join_path_unix_absolute_component_resets_previous_path() {
    let parser = unix_path(false);

    assert_eq!(parser.join_path(["/a", "/b", "c",]), "/b/c");
}
