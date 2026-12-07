//! Pure-Rust S3 HTTP client with AWS Signature Version 4 (`AWS4-HMAC-SHA256`) and XML parsing.

use std::{
    fmt::Write as _,
    io::Read,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use hmac::{Hmac, Mac};
use quick_xml::{Reader, events::Event};
use sha2::Sha256;

use crate::{classifier::sha256_hex, model::S3Config};

use super::SyncError;

type HmacSha256 = Hmac<Sha256>;

const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

/// Object entry returned by `ListObjectsV2`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct S3ObjectInfo {
    pub key: String,
    pub last_modified: Option<String>,
    pub etag: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedEndpoint {
    scheme: String,
    host: String,
    port: Option<u16>,
    base_path: String,
}

/// Pure-Rust S3-compatible client using `ureq` (`rustls`) and AWS SigV4 signing.
pub struct S3Client {
    agent: ureq::Agent,
    endpoint: ParsedEndpoint,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: String,
    secret_access_key: String,
    force_path_style: bool,
}

impl std::fmt::Debug for S3Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Client")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("prefix", &self.prefix)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .field("force_path_style", &self.force_path_style)
            .finish()
    }
}

/// Deterministic SigV4 output headers and intermediate canonical forms (useful for verification).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigV4Signature {
    pub host: String,
    pub x_amz_date: String,
    pub x_amz_content_sha256: String,
    pub authorization: String,
    pub canonical_request: String,
    pub string_to_sign: String,
    pub signature: String,
}

impl S3Client {
    /// Creates a configured [`S3Client`] from [`S3Config`] and secret access key.
    pub fn from_config(config: &S3Config, secret_access_key: &str) -> Result<Self, SyncError> {
        let endpoint_raw = config.endpoint.trim();
        if endpoint_raw.is_empty() {
            return Err(SyncError::Config("S3 endpoint is required".to_owned()));
        }
        let bucket = config.bucket.trim();
        if bucket.is_empty() {
            return Err(SyncError::Config("S3 bucket is required".to_owned()));
        }
        let access_key = config.access_key_id.trim();
        if access_key.is_empty() {
            return Err(SyncError::Config("S3 access_key_id is required".to_owned()));
        }
        if secret_access_key.trim().is_empty() {
            return Err(SyncError::Credential(
                "S3 secret_access_key is missing".to_owned(),
            ));
        }

        let region = if config.region.trim().is_empty() {
            "us-east-1".to_owned()
        } else {
            config.region.trim().to_owned()
        };

        let endpoint = parse_endpoint(endpoint_raw)?;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .timeout_write(Duration::from_secs(60))
            .build();

        let trimmed_prefix = config.prefix.trim().trim_start_matches('/');
        let prefix = if trimmed_prefix.is_empty() {
            String::new()
        } else if trimmed_prefix.ends_with('/') {
            trimmed_prefix.to_owned()
        } else {
            format!("{trimmed_prefix}/")
        };

        Ok(Self {
            agent,
            endpoint,
            region,
            bucket: bucket.to_owned(),
            prefix,
            access_key_id: access_key.to_owned(),
            secret_access_key: secret_access_key.to_owned(),
            force_path_style: config.force_path_style,
        })
    }

    /// Verifies connectivity, credentials, and bucket access via `HEAD` bucket with `ListObjectsV2` fallback.
    pub fn head_bucket_or_list_one(&self) -> Result<(), SyncError> {
        match self.execute_request("HEAD", "", &[], &[], None) {
            Ok(_) => Ok(()),
            Err(SyncError::HttpStatus { status, .. }) if status == 403 || status == 405 => {
                let mut params = vec![("list-type", "2"), ("max-keys", "1")];
                if !self.prefix.is_empty() {
                    params.push(("prefix", self.prefix.as_str()));
                }
                let _ = self.execute_request("GET", "", &params, &[], None)?;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Checks whether an object exists (`2xx` => `Ok(true)`, `404` => `Ok(false)`).
    pub fn head_object(&self, key: &str) -> Result<bool, SyncError> {
        match self.execute_request("HEAD", key, &[], &[], None) {
            Ok(_) => Ok(true),
            Err(SyncError::HttpStatus { status: 404, .. }) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Downloads an object's bytes (`404` => `Ok(None)`).
    pub fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        match self.execute_request("GET", key, &[], &[], None) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(SyncError::HttpStatus { status: 404, .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Uploads an object to `key` with `content_type`.
    pub fn put_object(&self, key: &str, bytes: &[u8], content_type: &str) -> Result<(), SyncError> {
        let _ = self.execute_request("PUT", key, &[], bytes, Some(content_type))?;
        Ok(())
    }

    /// Deletes an object at `key` (treats `404` as success).
    #[allow(dead_code)]
    pub fn delete_object(&self, key: &str) -> Result<(), SyncError> {
        match self.execute_request("DELETE", key, &[], &[], None) {
            Ok(_) | Err(SyncError::HttpStatus { status: 404, .. }) => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Lists all objects matching `prefix` using paginated `ListObjectsV2` requests.
    pub fn list_objects_v2(&self, prefix: &str) -> Result<Vec<S3ObjectInfo>, SyncError> {
        let mut results = Vec::new();
        let mut continuation_token: Option<String> = None;

        loop {
            let mut query_params: Vec<(&str, &str)> = vec![("list-type", "2")];
            if !prefix.is_empty() {
                query_params.push(("prefix", prefix));
            }
            if let Some(token) = continuation_token.as_deref() {
                query_params.push(("continuation-token", token));
            }

            let raw = self.execute_request("GET", "", &query_params, &[], None)?;
            let xml = String::from_utf8(raw)
                .map_err(|e| SyncError::Xml(format!("invalid UTF-8 in ListObjectsV2 XML: {e}")))?;
            let page = parse_list_objects_v2_xml(&xml)?;
            results.extend(page.contents);

            if page.is_truncated {
                if let Some(next) = page.next_continuation_token.filter(|s| !s.is_empty()) {
                    continuation_token = Some(next);
                } else {
                    return Err(SyncError::Xml(
                        "ListObjectsV2 returned IsTruncated=true without NextContinuationToken"
                            .to_owned(),
                    ));
                }
            } else {
                break;
            }
        }

        Ok(results)
    }

    fn execute_request(
        &self,
        method: &str,
        key: &str,
        query_params: &[(&str, &str)],
        payload: &[u8],
        content_type: Option<&str>,
    ) -> Result<Vec<u8>, SyncError> {
        let (host_header, canonical_uri) = self.build_host_and_uri(key);
        let canonical_query = build_canonical_query(query_params);
        let unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());

        let sig = sign_v4_request(
            method,
            &canonical_uri,
            &canonical_query,
            &host_header,
            payload,
            &self.region,
            &self.access_key_id,
            &self.secret_access_key,
            unix_secs,
        )?;

        let url = if canonical_query.is_empty() {
            format!("{}://{}{}", self.endpoint.scheme, sig.host, canonical_uri)
        } else {
            format!(
                "{}://{}{}?{}",
                self.endpoint.scheme, sig.host, canonical_uri, canonical_query
            )
        };

        let mut req = self
            .agent
            .request(method, &url)
            .set("Host", &sig.host)
            .set("x-amz-date", &sig.x_amz_date)
            .set("x-amz-content-sha256", &sig.x_amz_content_sha256)
            .set("Authorization", &sig.authorization);

        if let Some(ct) = content_type {
            req = req.set("Content-Type", ct);
        }

        let response = if !payload.is_empty() || method == "PUT" {
            req.send_bytes(payload)
        } else {
            req.call()
        };

        match response {
            Ok(resp) => {
                if method == "HEAD" {
                    return Ok(Vec::new());
                }
                let mut bytes = Vec::new();
                resp.into_reader()
                    .take(MAX_DOWNLOAD_BYTES)
                    .read_to_end(&mut bytes)
                    .map_err(|e| {
                        SyncError::Transport(format!("failed reading S3 response: {e}"))
                    })?;
                Ok(bytes)
            }
            Err(ureq::Error::Status(status, resp)) => {
                let body = resp.into_string().unwrap_or_default();
                let summary = extract_s3_error_message(&body)
                    .unwrap_or_else(|| format!("S3 returned HTTP {status}"));
                Err(SyncError::HttpStatus {
                    status,
                    message: summary,
                })
            }
            Err(ureq::Error::Transport(err)) => Err(SyncError::Transport(err.to_string())),
        }
    }

    fn build_host_and_uri(&self, key: &str) -> (String, String) {
        let clean_key = key.trim_start_matches('/');
        if self.force_path_style {
            let host = format_host_header(
                &self.endpoint.host,
                self.endpoint.port,
                &self.endpoint.scheme,
            );
            let encoded_bucket = uri_encode(&self.bucket, true);
            let uri = if clean_key.is_empty() {
                format!("{}/{}", self.endpoint.base_path, encoded_bucket)
            } else {
                format!(
                    "{}/{}/{}",
                    self.endpoint.base_path,
                    encoded_bucket,
                    uri_encode(clean_key, false)
                )
            };
            (host, uri)
        } else {
            let virtual_host = format!("{}.{}", self.bucket, self.endpoint.host);
            let host = format_host_header(&virtual_host, self.endpoint.port, &self.endpoint.scheme);
            let uri = if clean_key.is_empty() {
                if self.endpoint.base_path.is_empty() {
                    "/".to_owned()
                } else {
                    format!("{}/", self.endpoint.base_path)
                }
            } else {
                format!(
                    "{}/{}",
                    self.endpoint.base_path,
                    uri_encode(clean_key, false)
                )
            };
            (host, uri)
        }
    }
}

/// Computes AWS Signature Version 4 headers for a single S3 HTTP request.
#[allow(clippy::too_many_arguments)]
pub fn sign_v4_request(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host_header: &str,
    payload: &[u8],
    region: &str,
    access_key_id: &str,
    secret_access_key: &str,
    unix_secs: u64,
) -> Result<SigV4Signature, SyncError> {
    let (amz_date, date_stamp) = format_utc_timestamps(unix_secs);
    let payload_hash = sha256_hex(payload);

    let canonical_headers =
        format!("host:{host_header}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_request_hash = sha256_hex(canonical_request.as_bytes());
    let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");

    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

    let mut secret_prefixed = Vec::with_capacity(4 + secret_access_key.len());
    secret_prefixed.extend_from_slice(b"AWS4");
    secret_prefixed.extend_from_slice(secret_access_key.as_bytes());
    let k_date = hmac_sha256(&secret_prefixed, date_stamp.as_bytes())?;
    secret_prefixed.fill(0);
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, b"s3")?;
    let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
    let sig_bytes = hmac_sha256(&k_signing, string_to_sign.as_bytes())?;
    let signature = hex::encode(sig_bytes);

    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    Ok(SigV4Signature {
        host: host_header.to_owned(),
        x_amz_date: amz_date,
        x_amz_content_sha256: payload_hash,
        authorization,
        canonical_request,
        string_to_sign,
        signature,
    })
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<[u8; 32], SyncError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| SyncError::Crypto(format!("HMAC key init failed: {e}")))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().into())
}

fn parse_endpoint(raw: &str) -> Result<ParsedEndpoint, SyncError> {
    let trimmed = raw.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https".to_owned(), r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http".to_owned(), r)
    } else {
        return Err(SyncError::Config(
            "S3 endpoint must start with http:// or https://".to_owned(),
        ));
    };

    if rest.contains('?') || rest.contains('#') {
        return Err(SyncError::Config(
            "S3 endpoint cannot contain query or fragment".to_owned(),
        ));
    }

    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };

    if authority.is_empty() || authority.contains('@') {
        return Err(SyncError::Config(
            "S3 endpoint has invalid host authority".to_owned(),
        ));
    }

    let (host, port) = if authority.starts_with('[') {
        // IPv6 literal: [::1] or [::1]:9000
        let end_bracket = authority
            .find(']')
            .ok_or_else(|| SyncError::Config("invalid IPv6 host in S3 endpoint".to_owned()))?;
        let host_part = &authority[..=end_bracket];
        let after = &authority[end_bracket + 1..];
        if after.is_empty() {
            (host_part.to_owned(), None)
        } else if let Some(port_str) = after.strip_prefix(':') {
            let p = port_str
                .parse::<u16>()
                .map_err(|_| SyncError::Config("invalid port in S3 endpoint".to_owned()))?;
            (host_part.to_owned(), Some(p))
        } else {
            return Err(SyncError::Config(
                "invalid S3 endpoint authority".to_owned(),
            ));
        }
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        if h.is_empty() {
            return Err(SyncError::Config("empty host in S3 endpoint".to_owned()));
        }
        let p = port_str
            .parse::<u16>()
            .map_err(|_| SyncError::Config("invalid port in S3 endpoint".to_owned()))?;
        (h.to_owned(), Some(p))
    } else {
        (authority.to_owned(), None)
    };

    let clean_base = path_part.trim_end_matches('/');
    let base_path = if clean_base.is_empty() || clean_base == "/" {
        String::new()
    } else if clean_base.starts_with('/') {
        clean_base.to_owned()
    } else {
        format!("/{clean_base}")
    };

    Ok(ParsedEndpoint {
        scheme,
        host,
        port,
        base_path,
    })
}

fn format_host_header(host: &str, port: Option<u16>, scheme: &str) -> String {
    match port {
        Some(p) if !((scheme == "http" && p == 80) || (scheme == "https" && p == 443)) => {
            format!("{host}:{p}")
        }
        _ => host.to_owned(),
    }
}

/// Encodes a URI path or query component according to AWS SigV4 rules.
#[must_use]
pub fn uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        let unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && byte == b'/');
        if unreserved {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Encodes and sorts query parameters lexicographically for AWS SigV4 canonical query string.
#[must_use]
pub fn build_canonical_query(params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (uri_encode(k, true), uri_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Formats a Unix timestamp in seconds as `(YYYYMMDDTHHMMSSZ, YYYYMMDD)` in UTC.
#[must_use]
pub fn format_utc_timestamps(unix_secs: u64) -> (String, String) {
    let days = (unix_secs / 86_400) as i64;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let (year, month, day) = civil_from_days(days);
    let date_stamp = format!("{year:04}{month:02}{day:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{minute:02}{second:02}Z");
    (amz_date, date_stamp)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

#[derive(Debug, Default)]
struct ListObjectsPage {
    contents: Vec<S3ObjectInfo>,
    is_truncated: bool,
    next_continuation_token: Option<String>,
}

fn parse_list_objects_v2_xml(xml: &str) -> Result<ListObjectsPage, SyncError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);

    let mut page = ListObjectsPage::default();
    let mut in_contents = false;
    let mut current_obj: Option<S3ObjectInfo> = None;
    let mut active_tag: Option<Vec<u8>> = None;
    let mut text_buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name().as_ref().to_vec();
                if name == b"Contents" {
                    in_contents = true;
                    current_obj = Some(S3ObjectInfo::default());
                    active_tag = None;
                } else if in_contents {
                    if matches!(
                        name.as_slice(),
                        b"Key" | b"LastModified" | b"ETag" | b"Size"
                    ) {
                        active_tag = Some(name);
                        text_buf.clear();
                    }
                } else if matches!(name.as_slice(), b"IsTruncated" | b"NextContinuationToken") {
                    active_tag = Some(name);
                    text_buf.clear();
                }
            }
            Ok(Event::Text(e)) if active_tag.is_some() => {
                let decoded = e
                    .unescape()
                    .map_err(|err| SyncError::Xml(format!("XML unescape error: {err}")))?;
                text_buf.push_str(&decoded);
            }
            Ok(Event::CData(e)) if active_tag.is_some() => {
                text_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(e)) => {
                let name = e.local_name().as_ref().to_vec();
                if name == b"Contents" {
                    if let Some(obj) = current_obj.take()
                        && !obj.key.is_empty()
                    {
                        page.contents.push(obj);
                    }
                    in_contents = false;
                    active_tag = None;
                    text_buf.clear();
                } else if active_tag.as_deref() == Some(name.as_slice()) {
                    if in_contents {
                        if let Some(obj) = current_obj.as_mut() {
                            match name.as_slice() {
                                b"Key" => obj.key = text_buf.clone(),
                                b"LastModified" => {
                                    let trimmed = text_buf.trim();
                                    if !trimmed.is_empty() {
                                        obj.last_modified = Some(trimmed.to_owned());
                                    }
                                }
                                b"ETag" => {
                                    let trimmed = text_buf.trim().trim_matches('"');
                                    if !trimmed.is_empty() {
                                        obj.etag = Some(trimmed.to_owned());
                                    }
                                }
                                b"Size" => {
                                    obj.size = text_buf.trim().parse::<u64>().ok();
                                }
                                _ => {}
                            }
                        }
                    } else {
                        match name.as_slice() {
                            b"IsTruncated" => {
                                page.is_truncated = text_buf.trim().eq_ignore_ascii_case("true");
                            }
                            b"NextContinuationToken" => {
                                let trimmed = text_buf.trim();
                                if !trimmed.is_empty() {
                                    page.next_continuation_token = Some(trimmed.to_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                    active_tag = None;
                    text_buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(SyncError::Xml(format!(
                    "failed to parse ListObjectsV2 XML: {err}"
                )));
            }
        }
    }

    Ok(page)
}

fn extract_s3_error_message(body: &str) -> Option<String> {
    if body.trim().is_empty() {
        return None;
    }
    let mut reader = Reader::from_str(body);
    let mut code: Option<String> = None;
    let mut message: Option<String> = None;
    let mut active_tag: Option<Vec<u8>> = None;
    let mut buf = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.local_name().as_ref().to_vec();
                if matches!(name.as_slice(), b"Code" | b"Message") {
                    active_tag = Some(name);
                    buf.clear();
                }
            }
            Ok(Event::Text(e)) if active_tag.is_some() => {
                if let Ok(decoded) = e.unescape() {
                    buf.push_str(&decoded);
                }
            }
            Ok(Event::End(e)) => {
                let name = e.local_name().as_ref().to_vec();
                if active_tag.as_deref() == Some(name.as_slice()) {
                    let trimmed = buf.trim().to_owned();
                    if !trimmed.is_empty() {
                        if name == b"Code" {
                            code = Some(trimmed);
                        } else if name == b"Message" {
                            message = Some(trimmed);
                        }
                    }
                    active_tag = None;
                    buf.clear();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }

    match (code, message) {
        (Some(c), Some(m)) => Some(format!("{c}: {m}")),
        (Some(c), None) => Some(c),
        (None, Some(m)) => Some(m),
        (None, None) => {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.chars().take(200).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigv4_deterministic_signature_vector() {
        // Known deterministic SigV4 test vector (AWS S3 GET Object example adapted with fixed inputs)
        // Timestamp: 2013-05-24T00:00:00Z = 1369353600
        let (amz_date, date_stamp) = format_utc_timestamps(1_369_353_600);
        assert_eq!(amz_date, "20130524T000000Z");
        assert_eq!(date_stamp, "20130524");

        let query = build_canonical_query(&[("prefix", "apaste/items/"), ("list-type", "2")]);
        assert_eq!(query, "list-type=2&prefix=apaste%2Fitems%2F");

        let sig = sign_v4_request(
            "GET",
            "/examplebucket/test.txt",
            "",
            "s3.amazonaws.com",
            b"",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            1_369_353_600,
        )
        .unwrap();

        assert_eq!(
            sig.x_amz_content_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sig.canonical_request,
            "GET\n/examplebucket/test.txt\n\nhost:s3.amazonaws.com\nx-amz-content-sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\nx-amz-date:20130524T000000Z\n\nhost;x-amz-content-sha256;x-amz-date\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sig.signature,
            "0fcb291c4b47980ad34dd9a29532ceae67b48e45de3d6054873b430740567ec2"
        );
        assert_eq!(
            sig.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=0fcb291c4b47980ad34dd9a29532ceae67b48e45de3d6054873b430740567ec2"
        );

        // Repeat call produces identical signature
        let sig2 = sign_v4_request(
            "GET",
            "/examplebucket/test.txt",
            "",
            "s3.amazonaws.com",
            b"",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            1_369_353_600,
        )
        .unwrap();
        assert_eq!(sig, sig2);
    }

    #[test]
    fn parses_endpoints_and_builds_path_and_virtual_hosted_urls() {
        let mut cfg = S3Config {
            endpoint: "http://127.0.0.1:9000/".to_owned(),
            bucket: "apaste-sync".to_owned(),
            access_key_id: "minioadmin".to_owned(),
            force_path_style: true,
            ..S3Config::default()
        };
        let path_client = S3Client::from_config(&cfg, "miniosecret").unwrap();
        let (h1, u1) = path_client.build_host_and_uri("apaste/items/abc 1.json");
        assert_eq!(h1, "127.0.0.1:9000");
        assert_eq!(u1, "/apaste-sync/apaste/items/abc%201.json");

        cfg.endpoint = "https://s3.us-west-2.amazonaws.com".to_owned();
        cfg.force_path_style = false;
        let vhost_client = S3Client::from_config(&cfg, "miniosecret").unwrap();
        let (h2, u2) = vhost_client.build_host_and_uri("apaste/items/abc.json");
        assert_eq!(h2, "apaste-sync.s3.us-west-2.amazonaws.com");
        assert_eq!(u2, "/apaste/items/abc.json");
    }

    #[test]
    fn parses_list_objects_v2_xml_with_pagination() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
            <Name>apaste-bucket</Name>
            <Prefix>apaste/items/</Prefix>
            <IsTruncated>true</IsTruncated>
            <NextContinuationToken>tok-2</NextContinuationToken>
            <Contents>
                <Key>apaste/items/item-1.json</Key>
                <LastModified>2026-12-07T08:00:00.000Z</LastModified>
                <ETag>"abc123"</ETag>
                <Size>512</Size>
            </Contents>
            <Contents>
                <Key>apaste/items/item-2.json</Key>
                <LastModified>2026-12-07T08:01:00.000Z</LastModified>
                <Size>128</Size>
            </Contents>
        </ListBucketResult>"#;

        let page = parse_list_objects_v2_xml(xml).unwrap();
        assert!(page.is_truncated);
        assert_eq!(page.next_continuation_token.as_deref(), Some("tok-2"));
        assert_eq!(page.contents.len(), 2);
        assert_eq!(page.contents[0].key, "apaste/items/item-1.json");
        assert_eq!(page.contents[0].etag.as_deref(), Some("abc123"));
        assert_eq!(page.contents[0].size, Some(512));
        assert_eq!(page.contents[1].key, "apaste/items/item-2.json");
        assert_eq!(page.contents[1].etag, None);
        assert_eq!(page.contents[1].size, Some(128));
    }
}
