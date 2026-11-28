//! `lql attach <ID> <FILE>`: upload a file to Linear and attach it.
//!
//! Three steps: `fileUpload` (signed URL), HTTP PUT of the bytes, and
//! `attachmentCreate`. The PUT goes through an `Uploader` so tests can use
//! `FakeLinear` without the network.

use crate::cli::AttachOpts;
use crate::client::{Client, GraphQLClient};
use crate::config::Config;
use std::path::Path;

/// `PUT url` with headers; returns the HTTP status.
pub type Uploader<'a> = &'a dyn Fn(&str, &[(String, String)], &str, Vec<u8>) -> Result<u16, String>;

pub fn run(config: &Config, opts: &AttachOpts) -> Result<(), String> {
    let client = Client::new(&config.auth)?;
    let put = |url: &str, headers: &[(String, String)], content_type: &str, body: Vec<u8>| {
        crate::client::put_bytes(url, headers, content_type, body)
    };
    println!("{}", attach_output(&client, &put, opts)?);
    Ok(())
}

fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("txt" | "log") => "text/plain",
        Some("md") => "text/markdown",
        Some("json") => "application/json",
        Some("csv") => "text/csv",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

pub(crate) fn attach_output(
    client: &dyn GraphQLClient,
    put: Uploader<'_>,
    opts: &AttachOpts,
) -> Result<String, String> {
    let path = Path::new(&opts.file);
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", opts.file))?;
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("file name is not valid UTF-8")?
        .to_string();
    let ctype = content_type(path);
    let issue =
        crate::commands::update::find_issue_by_identifier(client, &opts.issue_id.to_string())?;
    let issue_uuid = issue["id"].as_str().ok_or("Could not get issue UUID")?;

    let data = client.query(
        crate::queries::FILE_UPLOAD_MUTATION,
        serde_json::json!({"contentType": ctype, "filename": filename, "size": bytes.len()}),
    )?;
    let upload = &data["fileUpload"]["uploadFile"];
    let (Some(upload_url), Some(asset_url)) =
        (upload["uploadUrl"].as_str(), upload["assetUrl"].as_str())
    else {
        return Err("Linear did not return an upload URL".into());
    };
    let headers: Vec<(String, String)> = upload["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some((
                h["key"].as_str()?.to_string(),
                h["value"].as_str()?.to_string(),
            ))
        })
        .collect();
    let status = put(upload_url, &headers, ctype, bytes)?;
    if !(200..300).contains(&status) {
        return Err(format!("Upload of {filename} failed with HTTP {status}"));
    }

    let title = opts.title.clone().unwrap_or_else(|| filename.clone());
    let data = client.query(
        crate::queries::ATTACHMENT_CREATE_MUTATION,
        serde_json::json!({"input": {"issueId": issue_uuid, "title": title, "url": asset_url}}),
    )?;
    if data["attachmentCreate"]["success"].as_bool() != Some(true) {
        return Err(format!("Linear rejected the attachment of {filename}"));
    }
    let att = &data["attachmentCreate"]["attachment"];
    Ok(format!(
        "✓ {} attached to {}: {}",
        att["title"].as_str().unwrap_or(&title),
        opts.issue_id,
        att["url"].as_str().unwrap_or(asset_url)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_linear::FakeLinear;
    use std::cell::RefCell;

    #[test]
    fn test_attach_uploads_and_links() {
        let fake = FakeLinear::new();
        let k = fake.add_issue("x", None, 0.0);
        let dir = std::env::temp_dir().join(format!("lql-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.pdf");
        std::fs::write(&file, b"%PDF-1.4 test").unwrap();
        let seen = RefCell::new(Vec::new());
        let put = |url: &str, headers: &[(String, String)], ct: &str, body: Vec<u8>| {
            seen.borrow_mut().push((
                url.to_string(),
                headers.to_vec(),
                ct.to_string(),
                body.len(),
            ));
            Ok(200)
        };
        let opts = AttachOpts {
            issue_id: k.parse().unwrap(),
            file: file.to_string_lossy().into(),
            title: None,
        };
        let out = attach_output(&fake, &put, &opts).unwrap();
        assert!(out.contains("notes.pdf attached to"), "{out}");
        assert_eq!(seen.borrow()[0].2, "application/pdf");
        assert_eq!(
            seen.borrow()[0].1,
            vec![("x-test".to_string(), "1".to_string())]
        );
        assert_eq!(fake.state.borrow().attachments.len(), 1);

        let fail = |_: &str, _: &[(String, String)], _: &str, _: Vec<u8>| Ok(403);
        assert!(
            attach_output(&fake, &fail, &opts)
                .unwrap_err()
                .contains("HTTP 403")
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
