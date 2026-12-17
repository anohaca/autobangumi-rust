use std::time::Duration;

use crate::module::network::request_url::{
    MultipartFile, ProxyConfig, RequestUrl, RequestUrlConfig, RequestUrlError,
};
use mockito::Matcher;

/// 测试中把重试等待设为 0，避免每个失败测试真的等 5 秒。
///
/// mockito 只启动本机 mock HTTP server，不连接外部网络。
fn test_client() -> RequestUrl {
    let config = RequestUrlConfig {
        retry_delay: Duration::ZERO,
        ..RequestUrlConfig::default()
    };

    RequestUrl::new(config).expect("test client should build")
}

#[test]
fn get_sends_default_headers() {
    let mut server = mockito::Server::new();

    let mock = server
        .mock("GET", "/feed")
        .match_header("user-agent", "Mozilla/5.0")
        .match_header("accept", "application/xml")
        .with_status(200)
        .with_body("<rss />")
        .create();

    let response = test_client()
        .get_url(&format!("{}/feed", server.url()), 3)
        .expect("GET should succeed");

    assert_eq!(response.status(), 200);
    assert_eq!(response.text().unwrap(), "<rss />");

    mock.assert();
}

#[test]
fn retry_zero_still_performs_exactly_one_attempt() {
    let mut server = mockito::Server::new();

    let mock = server
        .mock("GET", "/fail")
        .with_status(500)
        .expect(1)
        .create();

    let error = test_client()
        .get_url(&format!("{}/fail", server.url()), 0)
        .expect_err("HTTP 500 should fail");

    match error {
        RequestUrlError::RequestFailed { attempts, .. } => {
            assert_eq!(attempts, 1);
        }

        other => {
            panic!("unexpected error: {other:?}");
        }
    }

    mock.assert();
}

#[test]
fn get_retries_http_errors_and_can_recover() {
    let mut server = mockito::Server::new();

    // Mockito 在有多个可匹配 mock 时，会先使用仍有剩余
    // expectation 的前一个 mock，因此可以模拟：
    //
    // 第一次 -> 503
    // 第二次 -> 200

    let first = server
        .mock("GET", "/flaky")
        .with_status(503)
        .expect(1)
        .create();

    let second = server
        .mock("GET", "/flaky")
        .with_status(200)
        .with_body("ok")
        .expect(1)
        .create();

    let response = test_client()
        .get_url(&format!("{}/flaky", server.url()), 2)
        .expect("second attempt should succeed");

    assert_eq!(response.status(), 200);
    assert_eq!(response.text().unwrap(), "ok");

    first.assert();
    second.assert();
}

#[test]
fn post_url_sends_urlencoded_form() {
    let mut server = mockito::Server::new();

    let mock = server
        .mock("POST", "/submit")
        .match_header(
            "content-type",
            Matcher::Regex("^application/x-www-form-urlencoded".to_string()),
        )
        .match_body("a=1&b=two")
        .with_status(204)
        .create();

    let data = vec![
        ("a".to_string(), "1".to_string()),
        ("b".to_string(), "two".to_string()),
    ];

    let response = test_client()
        .post_url(&format!("{}/submit", server.url()), &data, 1)
        .expect("POST should succeed");

    assert_eq!(response.status(), 204);

    mock.assert();
}

#[test]
fn post_url_retries_server_errors() {
    let mut server = mockito::Server::new();

    let first = server
        .mock("POST", "/submit")
        .with_status(500)
        .expect(1)
        .create();

    let second = server
        .mock("POST", "/submit")
        .with_status(200)
        .expect(1)
        .create();

    let data = vec![("token".to_string(), "abc".to_string())];

    let response = test_client()
        .post_url(&format!("{}/submit", server.url()), &data, 2)
        .expect("second POST should succeed");

    assert_eq!(response.status(), 200);

    first.assert();
    second.assert();
}

#[test]
fn check_url_adds_http_scheme_and_uses_head() {
    let mut server = mockito::Server::new();

    let mock = server
        .mock("HEAD", "/health")
        .match_header("user-agent", "Mozilla/5.0")
        .match_header("accept", "application/xml")
        .with_status(200)
        .create();

    // 故意去掉 http://，测试 check_url 的自动补全。
    let bare_url = format!("{}/health", server.host_with_port());

    assert!(test_client().check_url(&bare_url));

    mock.assert();
}

#[test]
fn check_url_returns_false_for_error_status() {
    let mut server = mockito::Server::new();

    let mock = server.mock("HEAD", "/missing").with_status(404).create();

    assert!(!test_client().check_url(&format!("{}/missing", server.url())));

    mock.assert();
}

#[test]
fn post_form_sends_text_and_file_parts() {
    let mut server = mockito::Server::new();

    let mock = server
        .mock("POST", "/upload")
        .match_header(
            "content-type",
            Matcher::Regex("^multipart/form-data; boundary=".to_string()),
        )
        .match_body(Matcher::AllOf(vec![
            Matcher::Regex(r#"name="title""#.to_string()),
            Matcher::Regex("hello".to_string()),
            Matcher::Regex(r#"name="file""#.to_string()),
            Matcher::Regex(r#"filename="note.txt""#.to_string()),
            Matcher::Regex("text/plain".to_string()),
            Matcher::Regex("file-body".to_string()),
        ]))
        .with_status(200)
        .create();

    let data = vec![("title".to_string(), "hello".to_string())];

    let files =
        vec![MultipartFile::new("file", "note.txt", b"file-body".to_vec()).with_mime("text/plain")];

    let response = test_client()
        .post_form(&format!("{}/upload", server.url()), &data, &files)
        .expect("multipart POST should succeed");

    assert_eq!(response.status(), 200);

    mock.assert();
}

#[test]
fn proxy_credentials_are_percent_encoded() {
    let proxy = ProxyConfig::socks5("127.0.0.1", 1080).with_auth("user@example.com", "p:a ss/word");

    let url = proxy.to_proxy_url().expect("proxy URL should build");

    assert_eq!(url.scheme(), "socks5h");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.port(), Some(1080));

    // 重点检查不能直接安全拼接进 URL 的字符。
    let encoded = url.as_str();

    assert!(
        encoded.contains("user%40example.com"),
        "encoded URL was: {encoded}"
    );

    assert!(
        encoded.contains("p%3Aa%20ss%2Fword"),
        "encoded URL was: {encoded}"
    );
}

#[test]
fn http_proxy_url_is_constructed_without_string_concatenated_auth() {
    let proxy = ProxyConfig::http("proxy.example.com", 8080).with_auth("a@b", "c:d");

    let url = proxy.to_proxy_url().expect("proxy URL should build");

    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("proxy.example.com"));
    assert_eq!(url.port(), Some(8080));

    assert!(url.as_str().contains("a%40b"));
    assert!(url.as_str().contains("c%3Ad"));
}
