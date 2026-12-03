//! HTTP client implementation using WASI HTTP.

mod request;
mod response;

use std::str::FromStr;

use http::{HeaderMap, HeaderName, HeaderValue};
pub use request::*;
pub use response::*;
use wasi::http::types::Fields;

macro_rules! impl_http_method_builder {
    ($name:ident, $method:expr) => {
        #[allow(unused)]
        pub fn $name(url: impl IntoUri) -> RequestBuilder {
            use wasi::http::types::Method;
            Request::new($method, url)
        }
    };
}

impl_http_method_builder!(get, Method::Get);
impl_http_method_builder!(post, Method::Post);
impl_http_method_builder!(put, Method::Put);
impl_http_method_builder!(delete, Method::Delete);
impl_http_method_builder!(patch, Method::Patch);
impl_http_method_builder!(head, Method::Head);
impl_http_method_builder!(options, Method::Options);

fn header_map_to_fields(headers: &HeaderMap) -> Result<Fields, wasi::http::types::HeaderError> {
    let fields = Fields::new();
    // `iter()` yields each value of a repeated header separately, so append rather than set
    // (which would keep only the last one).
    for (key, value) in headers.iter() {
        fields.append(key.as_str(), value.as_bytes())?;
    }
    Ok(fields)
}

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("Invalid header name: {0}")]
    InvalidHeaderName(#[from] http::header::InvalidHeaderName),
    #[error("Invalid header value: {0}")]
    InvalidHeaderValue(#[from] http::header::InvalidHeaderValue),
}

fn fields_to_header_map(fields: &Fields) -> Result<HeaderMap, ConvertError> {
    let mut headers = HeaderMap::new();
    for (key, value) in fields.entries() {
        // `append` keeps repeated headers such as `Set-Cookie`; `insert` would drop all but one.
        // `from_bytes` keeps non-UTF-8 values intact instead of lossily rewriting them.
        headers.append(
            HeaderName::from_str(&key).map_err(ConvertError::InvalidHeaderName)?,
            HeaderValue::from_bytes(&value).map_err(ConvertError::InvalidHeaderValue)?,
        );
    }
    Ok(headers)
}
