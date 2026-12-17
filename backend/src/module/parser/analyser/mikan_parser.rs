use std::error::Error;
use std::fmt;

use regex::Regex;
use scraper::{Html, Selector};
use url::Url;

use crate::module::network::request_url::RequestUrl;
pub use crate::module::utils::{BoxError, FileImageStore, ImageStore};

pub trait MikanHttpClient: Send + Sync {
    fn get_html(&self, url: &str) -> Result<String, BoxError>;

    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError>;
}

impl MikanHttpClient for RequestUrl {
    fn get_html(&self, url: &str) -> Result<String, BoxError> {
        RequestUrl::get_html(self, url).map_err(|error| Box::new(error) as BoxError)
    }

    fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError> {
        RequestUrl::get_content(self, url).map_err(|error| Box::new(error) as BoxError)
    }
}

pub trait MikanParserService: Send + Sync {
    fn parse(&self, homepage: &str) -> Result<(String, String, Option<String>), MikanParserError>;
}

pub struct MikanParser<C, S>
where
    C: MikanHttpClient,
    S: ImageStore,
{
    client: C,
    image_store: S,
}

impl<C, S> MikanParser<C, S>
where
    C: MikanHttpClient,
    S: ImageStore,
{
    pub fn new(client: C, image_store: S) -> Self {
        Self {
            client,
            image_store,
        }
    }
}

impl<C, S> MikanParserService for MikanParser<C, S>
where
    C: MikanHttpClient,
    S: ImageStore,
{
    fn parse(&self, homepage: &str) -> Result<(String, String, Option<String>), MikanParserError> {
        mikan_parser_with(&self.client, &self.image_store, homepage)
    }
}

pub fn mikan_parser_with<C, S>(
    client: &C,
    image_store: &S,
    homepage: &str,
) -> Result<(String, String, Option<String>), MikanParserError>
where
    C: MikanHttpClient,
    S: ImageStore,
{
    let parsed_url =
        Url::parse(homepage).map_err(|error| MikanParserError::InvalidUrl(error.to_string()))?;

    let root_path = parsed_url
        .host_str()
        .ok_or_else(|| MikanParserError::InvalidUrl("homepage has no host".to_owned()))?;

    let content = client
        .get_html(homepage)
        .map_err(|error| MikanParserError::Network(error.to_string()))?;

    let soup = Html::parse_document(&content);

    let poster_selector = Selector::parse("div.bangumi-poster")
        .map_err(|error| MikanParserError::Html(error.to_string()))?;

    let title_selector = Selector::parse(r#"p.bangumi-title a[href^="/Home/Bangumi/"]"#)
        .map_err(|error| MikanParserError::Html(error.to_string()))?;

    // Python raises AttributeError if the poster div itself is absent.
    let poster = soup
        .select(&poster_selector)
        .next()
        .ok_or(MikanParserError::MissingPosterDiv)?;

    let official_title_raw = soup
        .select(&title_selector)
        .next()
        .ok_or(MikanParserError::MissingOfficialTitle)?
        .text()
        .collect::<String>();

    let season_re = Regex::new(r"第.*季").expect("constant Mikan season regex is valid");

    let official_title = season_re.replace(&official_title_raw, "").trim().to_owned();

    let poster_div = poster.value().attr("style");

    let Some(poster_div) = poster_div else {
        return Ok((String::new(), String::new(), None));
    };

    let poster_path = extract_poster_path(poster_div)?;

    let poster_path = poster_path.split('?').next().unwrap_or(poster_path);

    let image_url = format!("https://{root_path}{poster_path}");

    let img = client
        .get_content(&image_url)
        .map_err(|error| MikanParserError::Network(error.to_string()))?;

    let suffix = poster_path
        .rsplit('.')
        .next()
        .filter(|suffix| !suffix.is_empty())
        .ok_or_else(|| {
            MikanParserError::InvalidPosterStyle("poster path has no suffix".to_owned())
        })?;

    let poster_link = image_store
        .save_image(&img, suffix)
        .map_err(|error| MikanParserError::Image(error.to_string()))?;

    Ok((poster_link, official_title, Some(image_url)))
}

fn extract_poster_path(style: &str) -> Result<&str, MikanParserError> {
    let after = style
        .split_once("url('")
        .map(|(_, value)| value)
        .ok_or_else(|| MikanParserError::InvalidPosterStyle(style.to_owned()))?;

    after
        .split_once("')")
        .map(|(path, _)| path)
        .ok_or_else(|| MikanParserError::InvalidPosterStyle(style.to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MikanParserError {
    InvalidUrl(String),
    Network(String),
    Html(String),
    MissingPosterDiv,
    MissingOfficialTitle,
    InvalidPosterStyle(String),
    Image(String),
}

impl fmt::Display for MikanParserError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(error) => {
                write!(f, "invalid Mikan homepage URL: {error}")
            }
            Self::Network(error) => {
                write!(f, "Mikan request failed: {error}")
            }
            Self::Html(error) => {
                write!(f, "Mikan HTML parser error: {error}")
            }
            Self::MissingPosterDiv => f.write_str("Mikan page has no bangumi-poster div"),
            Self::MissingOfficialTitle => f.write_str("Mikan page has no official title"),
            Self::InvalidPosterStyle(style) => {
                write!(f, "invalid Mikan poster style: {style}")
            }
            Self::Image(error) => {
                write!(f, "failed to cache Mikan poster: {error}")
            }
        }
    }
}

impl Error for MikanParserError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::Mutex;

    struct MockHttp;

    impl MikanHttpClient for MockHttp {
        fn get_html(&self, _url: &str) -> Result<String, BoxError> {
            Ok(r#"
                <html>
                  <div class="bangumi-poster"
                       style="background-image: url('/images/poster.jpg?x=1')">
                  </div>
                  <p class="bangumi-title">
                    <a href="/Home/Bangumi/1">测试动画 第2季</a>
                  </p>
                </html>
                "#
            .to_owned())
        }

        fn get_content(&self, url: &str) -> Result<Vec<u8>, BoxError> {
            assert_eq!(url, "https://mikanani.me/images/poster.jpg");

            Ok(b"image".to_vec())
        }
    }

    struct MockStore {
        calls: Mutex<Vec<(Vec<u8>, String)>>,
    }

    impl ImageStore for MockStore {
        fn save_image(&self, bytes: &[u8], suffix: &str) -> Result<String, BoxError> {
            self.calls
                .lock()
                .unwrap()
                .push((bytes.to_vec(), suffix.to_owned()));

            Ok("posters/test.jpg".to_owned())
        }
    }

    #[test]
    fn parser_extracts_title_and_poster() {
        let store = MockStore {
            calls: Mutex::new(Vec::new()),
        };

        let result =
            mikan_parser_with(&MockHttp, &store, "https://mikanani.me/Home/Episode/1").unwrap();

        assert_eq!(
            result,
            (
                "posters/test.jpg".to_owned(),
                "测试动画".to_owned(),
                Some("https://mikanani.me/images/poster.jpg".to_owned())
            )
        );

        let calls = store.calls.lock().unwrap();

        assert_eq!(calls[0].1, "jpg");
    }

    struct NoStyleHttp;

    impl MikanHttpClient for NoStyleHttp {
        fn get_html(&self, _url: &str) -> Result<String, BoxError> {
            Ok(r#"
                <div class="bangumi-poster"></div>
                <p class="bangumi-title">
                  <a href="/Home/Bangumi/1">测试动画</a>
                </p>
                "#
            .to_owned())
        }

        fn get_content(&self, _url: &str) -> Result<Vec<u8>, BoxError> {
            Err(Box::new(io::Error::other("must not be called")))
        }
    }

    #[test]
    fn missing_style_returns_empty_tuple_like_python() {
        let store = MockStore {
            calls: Mutex::new(Vec::new()),
        };

        assert_eq!(
            mikan_parser_with(&NoStyleHttp, &store, "https://mikanani.me/Home/Episode/1",).unwrap(),
            (String::new(), String::new(), None)
        );
    }

    #[test]
    fn parser_reports_invalid_pages_and_image_failures() {
        let store = MockStore {
            calls: Mutex::new(Vec::new()),
        };
        assert!(matches!(
            mikan_parser_with(&MockHttp, &store, "not a url"),
            Err(MikanParserError::InvalidUrl(_))
        ));

        struct HtmlOnly(&'static str);
        impl MikanHttpClient for HtmlOnly {
            fn get_html(&self, _: &str) -> Result<String, BoxError> {
                Ok(self.0.to_owned())
            }
            fn get_content(&self, _: &str) -> Result<Vec<u8>, BoxError> {
                Ok(Vec::new())
            }
        }

        let missing_poster =
            HtmlOnly(r#"<p class="bangumi-title"><a href="/Home/Bangumi/1">Anime</a></p>"#);
        assert!(matches!(
            mikan_parser_with(&missing_poster, &store, "https://example.com/episode"),
            Err(MikanParserError::MissingPosterDiv)
        ));
        let missing_title = HtmlOnly(
            r#"<div class="bangumi-poster" style="background-image: url('/poster.jpg')"></div>"#,
        );
        assert!(matches!(
            mikan_parser_with(&missing_title, &store, "https://example.com/episode"),
            Err(MikanParserError::MissingOfficialTitle)
        ));
        let invalid_style = HtmlOnly(
            r#"<div class="bangumi-poster" style="background-image: none"></div><p class="bangumi-title"><a href="/Home/Bangumi/1">Anime</a></p>"#,
        );
        assert!(matches!(
            mikan_parser_with(&invalid_style, &store, "https://example.com/episode"),
            Err(MikanParserError::InvalidPosterStyle(_))
        ));
        let no_suffix = HtmlOnly(
            r#"<div class="bangumi-poster" style="background-image: url('/poster.')"></div><p class="bangumi-title"><a href="/Home/Bangumi/1">Anime</a></p>"#,
        );
        assert!(matches!(
            mikan_parser_with(&no_suffix, &store, "https://example.com/episode"),
            Err(MikanParserError::InvalidPosterStyle(_))
        ));

        struct NetworkFail;
        impl MikanHttpClient for NetworkFail {
            fn get_html(&self, _: &str) -> Result<String, BoxError> {
                Err(Box::new(io::Error::other("offline")))
            }
            fn get_content(&self, _: &str) -> Result<Vec<u8>, BoxError> {
                Err(Box::new(io::Error::other("offline")))
            }
        }
        assert!(matches!(
            mikan_parser_with(&NetworkFail, &store, "https://example.com/episode"),
            Err(MikanParserError::Network(_))
        ));
    }
}
