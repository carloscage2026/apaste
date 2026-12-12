use crate::classifier::{hex_lower, sha256_hex};
use crate::error::{CoreError, Result};
use crate::model::S3Config;
use chrono::Utc;
use hmac::{Hmac, Mac};
use quick_xml::Reader;
use quick_xml::events::Event;
use sha2::Sha256;
use std::io::Read as _;
use std::time::Duration;

const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
type HmacSha256 = Hmac<Sha256>;

/// S3 object entry returned by `ListObjectsV2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3ObjectSummary {
    pub key: String,
    pub last_modified: String,
    pub etag: String,
    pub size: u64,
}

/// Pure-Rust AWS Signature Version 4 S3 client built on `ureq` (rustls) and `quick-xml`.
#[derive(Debug, Clone)]
pub struct S3Client {
    endpoint_scheme: String,
    endpoint_host: String,
    endpoint_port: Option<u16>,
    region: String,
    bucket: String,
    access_key_id: String,
    secret_access_key: String,
    force_path_style: bool,
    agent: ureq::Agent,
}

struct SignedRequest {
    url: String,
    host: String,
    amz_date: String,
    payload_hash: String,
    authorization: String,
}

impl S3Client {
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        access_key_id: &str,
        secret_access_key: &str,
        force_path_style: bool,
    ) -> Result<Self> {
        let trimmed_endpoint = endpoint.trim().trim_end_matches('/');
        if trimmed_endpoint.is_empty() {
            return Err(CoreError::Sync("S3 endpoint URL is required".to_owned()));
        }
        let bucket = bucket.trim();
        if bucket.is_empty() {
            return Err(CoreError::Sync("S3 bucket name is required".to_owned()));
        }
        let access_key_id = access_key_id.trim();
        if access_key_id.is_empty() || secret_access_key.is_empty() {
            return Err(CoreError::Sync(
                "S3 Access Key ID and Secret Access Key are required".to_owned(),
            ));
        }
        let lower_ep = trimmed_endpoint.to_ascii_lowercase();
        let (scheme, rest) = if lower_ep.starts_with("https://") {
            ("https", &trimmed_endpoint[8..])
        } else if lower_ep.starts_with("http://") {
            ("http", &trimmed_endpoint[7..])
        } else {
            ("https", trimmed_endpoint)
        };
        let authority = rest.split('/').next().unwrap_or("");
        let (host, port) = parse_host_port(authority)?;
        let region = if region.trim().is_empty() {
            "us-east-1".to_owned()
        } else {
            region.trim().to_owned()
        };

        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(60))
            .timeout_write(Duration::from_secs(60))
            .build();

        Ok(Self {
            endpoint_scheme: scheme.to_owned(),
            endpoint_host: host,
            endpoint_port: port,
            region,
            bucket: bucket.to_owned(),
            access_key_id: access_key_id.to_owned(),
            secret_access_key: secret_access_key.to_owned(),
            force_path_style,
            agent,
        })
    }

    pub fn from_config(config: &S3Config, secret_access_key: &str) -> Result<Self> {
        Self::new(
            &config.endpoint,
            &config.region,
            &config.bucket,
            &config.access_key_id,
            secret_access_key,
            config.force_path_style,
        )
    }

    /// Test bucket connectivity (`HEAD` bucket; falls back to `ListObjectsV2 max-keys=1` on 403/405).
    pub fn head_bucket_or_list_one(&self, prefix: &str) -> Result<()> {
        match self.send_signed("HEAD", "", &[], &[], None) {
            Ok(_) => Ok(()),
            Err(S3HttpError::Status(403 | 405, _)) => {
                let mut query = vec![("list-type", "2".to_owned()), ("max-keys", "1".to_owned())];
                if !prefix.is_empty() {
                    query.push(("prefix", prefix.to_owned()));
                }
                self.send_signed("GET", "", &query, &[], None)
                    .map(|_| ())
                    .map_err(S3HttpError::into_core_error)
            }
            Err(err) => Err(err.into_core_error()),
        }
    }

    /// Paginated `ListObjectsV2` under `prefix`.
    pub fn list_objects_v2(&self, prefix: &str) -> Result<Vec<S3ObjectSummary>> {
        let mut results = Vec::new();
        let mut token: Option<String> = None;

        loop {
            let mut query = vec![("list-type", "2".to_owned())];
            if !prefix.is_empty() {
                query.push(("prefix", prefix.to_owned()));
            }
            if let Some(ref t) = token {
                query.push(("continuation-token", t.clone()));
            }

            let resp = self
                .send_signed("GET", "", &query, &[], None)
                .map_err(S3HttpError::into_core_error)?;
            let xml = String::from_utf8_lossy(&resp);
            let (mut page, next_token) = parse_list_objects_xml(&xml)?;
            results.append(&mut page);

            match next_token {
                Some(t) if !t.is_empty() => token = Some(t),
                _ => break,
            }
        }
        Ok(results)
    }

    pub fn head_object(&self, key: &str) -> Result<bool> {
        match self.send_signed("HEAD", key, &[], &[], None) {
            Ok(_) => Ok(true),
            Err(S3HttpError::Status(404, _)) => Ok(false),
            Err(err) => Err(err.into_core_error()),
        }
    }

    pub fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>> {
        match self.send_signed("GET", key, &[], &[], None) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(S3HttpError::Status(404, _)) => Ok(None),
            Err(err) => Err(err.into_core_error()),
        }
    }

    pub fn put_object(&self, key: &str, body: &[u8], content_type: &str) -> Result<()> {
        self.send_signed("PUT", key, &[], body, Some(content_type))
            .map(|_| ())
            .map_err(S3HttpError::into_core_error)
    }

    pub fn delete_object(&self, key: &str) -> Result<()> {
        match self.send_signed("DELETE", key, &[], &[], None) {
            Ok(_) | Err(S3HttpError::Status(404, _)) => Ok(()),
            Err(err) => Err(err.into_core_error()),
        }
    }

    fn build_host_and_path(&self, key: &str) -> (String, String) {
        let key_clean = key.trim_start_matches('/');
        if self.force_path_style {
            let host = format_host_header(
                &self.endpoint_scheme,
                &self.endpoint_host,
                self.endpoint_port,
            );
            let path = if key_clean.is_empty() {
                format!("/{}", uri_encode(&self.bucket, false))
            } else {
                format!(
                    "/{}/{}",
                    uri_encode(&self.bucket, false),
                    uri_encode(key_clean, true)
                )
            };
            (host, path)
        } else {
            let virtual_host = format!("{}.{}", self.bucket, self.endpoint_host);
            let host = format_host_header(&self.endpoint_scheme, &virtual_host, self.endpoint_port);
            let path = if key_clean.is_empty() {
                "/".to_owned()
            } else {
                format!("/{}", uri_encode(key_clean, true))
            };
            (host, path)
        }
    }

    fn sign_request(
        &self,
        method: &str,
        key: &str,
        query: &[(&str, String)],
        body: &[u8],
    ) -> Result<SignedRequest> {
        let (host, canonical_uri) = self.build_host_and_path(key);
        let canonical_query = build_canonical_query(query);
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = sha256_hex(body);

        let canonical_headers =
            format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );

        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let signing_key = derive_sigv4_key(&self.secret_access_key, &date_stamp, &self.region)?;
        let signature = hmac_sha256_hex(&signing_key, string_to_sign.as_bytes())?;
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key_id
        );

        let url = if canonical_query.is_empty() {
            format!("{}://{host}{canonical_uri}", self.endpoint_scheme)
        } else {
            format!(
                "{}://{host}{canonical_uri}?{canonical_query}",
                self.endpoint_scheme
            )
        };

        Ok(SignedRequest {
            url,
            host,
            amz_date,
            payload_hash,
            authorization,
        })
    }

    fn send_signed(
        &self,
        method: &str,
        key: &str,
        query: &[(&str, String)],
        body: &[u8],
        content_type: Option<&str>,
    ) -> std::result::Result<Vec<u8>, S3HttpError> {
        let signed = self
            .sign_request(method, key, query, body)
            .map_err(S3HttpError::Core)?;

        let mut req = self
            .agent
            .request(method, &signed.url)
            .set("Host", &signed.host)
            .set("x-amz-date", &signed.amz_date)
            .set("x-amz-content-sha256", &signed.payload_hash)
            .set("Authorization", &signed.authorization);
        if let Some(ct) = content_type {
            req = req.set("Content-Type", ct);
        }

        let response = if body.is_empty() {
            req.call()
        } else {
            req.send_bytes(body)
        };

        match response {
            Ok(resp) => {
                let mut out = Vec::new();
                resp.into_reader()
                    .take(MAX_DOWNLOAD_BYTES)
                    .read_to_end(&mut out)
                    .map_err(|e| S3HttpError::Core(CoreError::Io(e)))?;
                Ok(out)
            }
            Err(ureq::Error::Status(code, resp)) => {
                let body_text = resp.into_string().unwrap_or_default();
                let msg = parse_s3_error_xml(&body_text).unwrap_or_else(|| format!("HTTP {code}"));
                Err(S3HttpError::Status(code, msg))
            }
            Err(ureq::Error::Transport(t)) => Err(S3HttpError::Core(CoreError::Sync(format!(
                "transport error: {t}"
            )))),
        }
    }
}

enum S3HttpError {
    Status(u16, String),
    Core(CoreError),
}

impl S3HttpError {
    fn into_core_error(self) -> CoreError {
        match self {
            Self::Status(code, msg) => CoreError::Sync(format!("S3 error (HTTP {code}): {msg}")),
            Self::Core(err) => err,
        }
    }
}

fn parse_host_port(authority: &str) -> Result<(String, Option<u16>)> {
    if authority.is_empty() {
        return Err(CoreError::Sync("invalid S3 endpoint host".to_owned()));
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (ipv6, tail) = rest
            .split_once(']')
            .ok_or_else(|| CoreError::Sync("malformed IPv6 endpoint".to_owned()))?;
        let port = if let Some(p) = tail.strip_prefix(':') {
            Some(
                p.parse::<u16>()
                    .map_err(|_| CoreError::Sync("invalid port in endpoint".to_owned()))?,
            )
        } else {
            None
        };
        Ok((format!("[{ipv6}]"), port))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| CoreError::Sync("invalid port in endpoint".to_owned()))?;
        Ok((h.to_owned(), Some(port)))
    } else {
        Ok((authority.to_owned(), None))
    }
}

fn format_host_header(scheme: &str, host: &str, port: Option<u16>) -> String {
    match (scheme, port) {
        (_, None) | ("http", Some(80)) | ("https", Some(443)) => host.to_owned(),
        (_, Some(p)) => format!("{host}:{p}"),
    }
}

/// RFC 3986 / SigV4 percent-encoding.
pub fn uri_encode(input: &str, preserve_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (preserve_slash && byte == b'/');
        if keep {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

fn build_canonical_query(query: &[(&str, String)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    let mut mac =
        HmacSha256::new_from_slice(key).map_err(|_| CoreError::Sync("HMAC init failed".into()))?;
    mac.update(data);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> Result<String> {
    Ok(hex_lower(&hmac_sha256(key, data)?))
}

fn derive_sigv4_key(secret: &str, date_stamp: &str, region: &str) -> Result<Vec<u8>> {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes())?;
    let k_region = hmac_sha256(&k_date, region.as_bytes())?;
    let k_service = hmac_sha256(&k_region, b"s3")?;
    hmac_sha256(&k_service, b"aws4_request")
}

#[derive(Default)]
struct XmlContentsBuilder {
    key: String,
    last_modified: String,
    etag: String,
    size_str: String,
}

impl XmlContentsBuilder {
    fn clear(&mut self) {
        self.key.clear();
        self.last_modified.clear();
        self.etag.clear();
        self.size_str.clear();
    }

    fn push_field(&mut self, tag: &str, text: &str) {
        match tag {
            "Key" => self.key.push_str(text),
            "LastModified" => self.last_modified.push_str(text),
            "ETag" => self.etag.push_str(text),
            "Size" => self.size_str.push_str(text),
            _ => {}
        }
    }

    fn finish(&self) -> Option<S3ObjectSummary> {
        if self.key.is_empty() {
            return None;
        }
        Some(S3ObjectSummary {
            key: self.key.clone(),
            last_modified: self.last_modified.clone(),
            etag: self.etag.trim_matches('"').to_owned(),
            size: self.size_str.trim().parse().unwrap_or(0),
        })
    }
}

fn parse_list_objects_xml(xml: &str) -> Result<(Vec<S3ObjectSummary>, Option<String>)> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut items = Vec::new();
    let mut in_contents = false;
    let mut cur_tag = String::new();
    let mut cur = XmlContentsBuilder::default();
    let mut is_truncated_str = String::new();
    let mut next_token = String::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "Contents" {
                    in_contents = true;
                    cur.clear();
                } else if !in_contents && name == "IsTruncated" {
                    is_truncated_str.clear();
                } else if !in_contents && name == "NextContinuationToken" {
                    next_token.clear();
                }
                cur_tag = name;
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().map(|s| s.into_owned()).unwrap_or_default();
                if in_contents {
                    cur.push_field(&cur_tag, &text);
                } else {
                    match cur_tag.as_str() {
                        "IsTruncated" => is_truncated_str.push_str(&text),
                        "NextContinuationToken" => next_token.push_str(&text),
                        _ => {}
                    }
                }
            }
            Ok(Event::CData(e)) => {
                let text = String::from_utf8_lossy(e.as_ref());
                if in_contents {
                    cur.push_field(&cur_tag, &text);
                } else if cur_tag == "NextContinuationToken" {
                    next_token.push_str(&text);
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if name == "Contents" && in_contents {
                    in_contents = false;
                    if let Some(summary) = cur.finish() {
                        items.push(summary);
                    }
                }
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(CoreError::Sync(format!("XML parse error: {e}"))),
            _ => {}
        }
        buf.clear();
    }

    let is_truncated = is_truncated_str.trim().eq_ignore_ascii_case("true");
    let token = if is_truncated && !next_token.is_empty() {
        Some(next_token)
    } else {
        None
    };
    Ok((items, token))
}

fn parse_s3_error_xml(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut cur_tag = String::new();
    let mut code = String::new();
    let mut message = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                cur_tag = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().map(|s| s.into_owned()).unwrap_or_default();
                match cur_tag.as_str() {
                    "Code" => code.push_str(&text),
                    "Message" => message.push_str(&text),
                    _ => {}
                }
            }
            Ok(Event::End(_)) => {
                cur_tag.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
    if !code.is_empty() && !message.is_empty() {
        Some(format!("{code}: {message}"))
    } else if !message.is_empty() {
        Some(message)
    } else if !code.is_empty() {
        Some(code)
    } else {
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn encodes_sigv4_uri_and_parses_list_xml() {
        assert_eq!(
            uri_encode("apaste/items/a b.json", true),
            "apaste/items/a%20b.json"
        );
        let xml = r#"
            <ListBucketResult>
                <IsTruncated>true</IsTruncated>
                <NextContinuationToken>tok-2</NextContinuationToken>
                <Contents>
                    <Key>apaste/items/1.json</Key>
                    <LastModified>2026-01-01T00:00:00Z</LastModified>
                    <ETag>"abc123"</ETag>
                    <Size>42</Size>
                </Contents>
            </ListBucketResult>
        "#;
        let (items, next) = parse_list_objects_xml(xml).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].etag, "abc123");
        assert_eq!(next.as_deref(), Some("tok-2"));
    }
}
