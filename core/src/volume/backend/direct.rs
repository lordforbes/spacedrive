//! Read-only direct connections. OAuth refresh is persisted before tokens are used.

use super::{BackendType, CloudBackend, CloudServiceType, RawDirEntry, RawMetadata, VolumeBackend};
use crate::{
	crypto::cloud_credentials::{CloudCredential, CloudCredentialManager, CredentialData},
	ops::indexing::state::EntryKind,
	volume::error::VolumeError,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bytes::{Bytes, BytesMut};
use futures::{stream::BoxStream, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use std::{
	ops::Range,
	path::Path,
	sync::Arc,
	time::{Duration, SystemTime},
};
use tokio::sync::Mutex;
use uuid::Uuid;

const GOOGLE_API: &str = "https://www.googleapis.com/drive/v3/";
const GRAPH_API: &str = "https://graph.microsoft.com/v1.0/";
pub const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/drive.readonly";
pub const MICROSOFT_SCOPE: &str = "Files.Read offline_access";

pub struct DirectBackend {
	service: CloudServiceType,
	bucket: Option<CloudBackend>,
	credentials: Arc<CloudCredentialManager>,
	library: Uuid,
	fingerprint: String,
	token: Mutex<TokenState>,
	client: reqwest::Client,
	downloads: reqwest::Client,
	token_url: String,
	api_base: String,
}
struct TokenState {
	credential: CloudCredential,
	dirty: bool,
}
impl std::fmt::Debug for DirectBackend {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("DirectBackend")
			.field("service", &self.service)
			.finish_non_exhaustive()
	}
}

fn failure(message: &str) -> VolumeError {
	VolumeError::Platform(message.into())
}
fn read_only() -> VolumeError {
	VolumeError::ReadOnly("Cloud browsing connections do not modify remote files".into())
}

#[derive(Deserialize)]
pub struct TokenResponse {
	pub access_token: String,
	#[serde(default)]
	pub refresh_token: Option<String>,
	pub expires_in: Option<u64>,
	#[serde(default)]
	pub token_type: String,
}
impl std::fmt::Debug for TokenResponse {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("TokenResponse { .. }")
	}
}

pub fn token_endpoint(service: CloudServiceType) -> Result<&'static str, VolumeError> {
	match service {
		CloudServiceType::GoogleDrive => Ok("https://oauth2.googleapis.com/token"),
		CloudServiceType::OneDrive => {
			Ok("https://login.microsoftonline.com/common/oauth2/v2.0/token")
		}
		_ => Err(failure("This service does not use desktop OAuth")),
	}
}
pub fn http_client() -> Result<reqwest::Client, VolumeError> {
	reqwest::Client::builder()
		.https_only(true)
		.timeout(Duration::from_secs(60))
		.redirect(reqwest::redirect::Policy::none())
		.build()
		.map_err(|_| failure("Could not create cloud HTTP client"))
}

pub async fn exchange_code(
	service: CloudServiceType,
	client_id: &str,
	client_secret: &str,
	code: &str,
	verifier: &str,
	redirect: &str,
) -> Result<TokenResponse, VolumeError> {
	let mut form = vec![
		("grant_type", "authorization_code"),
		("client_id", client_id),
		("code", code),
		("code_verifier", verifier),
		("redirect_uri", redirect),
	];
	if service == CloudServiceType::GoogleDrive || !client_secret.is_empty() {
		form.push(("client_secret", client_secret));
	}
	let response = http_client()?
		.post(token_endpoint(service)?)
		.form(&form)
		.send()
		.await
		.map_err(|_| failure("Token exchange could not reach the provider"))?;
	decode_token(response).await
}
async fn decode_token(response: reqwest::Response) -> Result<TokenResponse, VolumeError> {
	if !response.status().is_success() {
		return Err(failure(
			"Provider declined authentication; reconnect this account",
		));
	}
	let token: TokenResponse = response
		.json()
		.await
		.map_err(|_| failure("Invalid provider token response"))?;
	if token.access_token.is_empty() || !token.token_type.eq_ignore_ascii_case("bearer") {
		return Err(failure("Provider returned an unusable access token"));
	}
	Ok(token)
}

impl DirectBackend {
	pub async fn new(
		manager: Arc<CloudCredentialManager>,
		library: Uuid,
		fingerprint: String,
		credential: CloudCredential,
		config: &Value,
	) -> Result<Self, VolumeError> {
		let service = credential.service;
		let bucket = if service == CloudServiceType::S3 {
			let CredentialData::AccessKey {
				access_key_id,
				secret_access_key,
				..
			} = &credential.data
			else {
				return Err(failure("Invalid S3 credentials"));
			};
			Some(
				CloudBackend::new_s3(
					config["bucket"]
						.as_str()
						.ok_or_else(|| failure("Missing bucket"))?,
					config["region"].as_str().unwrap_or("us-east-1"),
					access_key_id,
					secret_access_key,
					config["endpoint"].as_str().map(str::to_owned),
				)
				.await?,
			)
		} else {
			if !matches!(
				service,
				CloudServiceType::GoogleDrive | CloudServiceType::OneDrive
			) {
				return Err(failure("Unsupported direct connection"));
			}
			None
		};
		Ok(Self {
			service,
			bucket,
			credentials: manager,
			library,
			fingerprint,
			token: Mutex::new(TokenState {
				credential,
				dirty: false,
			}),
			client: http_client()?,
			downloads: reqwest::Client::builder()
				.https_only(true)
				.timeout(Duration::from_secs(180))
				.redirect(reqwest::redirect::Policy::limited(5))
				.build()
				.map_err(|_| failure("Could not create cloud download client"))?,
			token_url: token_endpoint(service).unwrap_or("").into(),
			api_base: if service == CloudServiceType::GoogleDrive {
				GOOGLE_API
			} else {
				GRAPH_API
			}
			.into(),
		})
	}

	pub(crate) async fn persist_current_credentials(&self) -> Result<(), VolumeError> {
		let mut state = self.token.lock().await;
		self.credentials
			.store_credential(self.library, &self.fingerprint, &state.credential)
			.await
			.map_err(|_| failure("Could not save account credentials"))?;
		state.dirty = false;
		Ok(())
	}

	async fn access_token(&self) -> Result<String, VolumeError> {
		let mut state = self.token.lock().await;
		if state.dirty {
			self.credentials
				.store_credential(self.library, &self.fingerprint, &state.credential)
				.await
				.map_err(|_| failure("Could not save refreshed account credentials"))?;
			state.dirty = false;
		}
		let current = &state.credential;
		let CredentialData::OAuth {
			access_token,
			refresh_token,
			client_id,
			client_secret,
		} = &current.data
		else {
			return Err(failure("Invalid OAuth credential"));
		};
		if current
			.expires_at
			.is_some_and(|expires| expires > chrono::Utc::now() + chrono::Duration::seconds(90))
			&& !access_token.is_empty()
		{
			return Ok(access_token.clone());
		}
		let mut form = vec![
			("grant_type", "refresh_token"),
			("client_id", client_id.as_str()),
			("refresh_token", refresh_token.as_str()),
		];
		if self.service == CloudServiceType::GoogleDrive {
			form.push(("client_secret", client_secret.as_str()));
		} else {
			form.push(("scope", MICROSOFT_SCOPE));
			if !client_secret.is_empty() {
				form.push(("client_secret", client_secret.as_str()));
			}
		}
		let response = self
			.client
			.post(&self.token_url)
			.form(&form)
			.send()
			.await
			.map_err(|_| failure("Could not refresh this account; check the connection"))?;
		let renewed = decode_token(response).await?;
		let credential = CloudCredential::new_oauth(
			self.service,
			renewed.access_token,
			renewed
				.refresh_token
				.unwrap_or_else(|| refresh_token.clone()),
			client_id.clone(),
			client_secret.clone(),
			Some(
				chrono::Utc::now()
					+ chrono::Duration::seconds(
						renewed.expires_in.unwrap_or(3600).min(86400) as i64
					),
			),
		);
		state.credential = credential;
		state.dirty = true;
		self.credentials
			.store_credential(self.library, &self.fingerprint, &state.credential)
			.await
			.map_err(|_| failure("Could not save refreshed account credentials"))?;
		state.dirty = false;
		match &state.credential.data {
			CredentialData::OAuth { access_token, .. } => Ok(access_token.clone()),
			_ => Err(failure("Invalid refreshed account credential")),
		}
	}

	fn item_id<'a>(&self, path: &'a Path) -> Result<&'a str, VolumeError> {
		let path = path
			.to_str()
			.ok_or_else(|| failure("Invalid provider path"))?
			.trim_matches('/');
		let id = path
			.rsplit('/')
			.next()
			.filter(|id| !id.is_empty())
			.unwrap_or("root");
		if !id
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b"_-!:".contains(&b))
		{
			return Err(failure("Invalid provider item identity"));
		}
		Ok(if id == "sd:my-drive" { "root" } else { id })
	}
	fn item_url(&self, path: &Path, suffix: &str) -> Result<url::Url, VolumeError> {
		let id = self.item_id(path)?;
		let mut url =
			url::Url::parse(&self.api_base).map_err(|_| failure("Invalid provider endpoint"))?;
		{
			let mut segments = url
				.path_segments_mut()
				.map_err(|_| failure("Invalid provider endpoint"))?;
			segments.pop_if_empty();
			if self.service == CloudServiceType::GoogleDrive {
				segments.push("files").push(id);
			} else if let Some(encoded) = id.strip_prefix("sd:item:") {
				let bytes = URL_SAFE_NO_PAD
					.decode(encoded)
					.map_err(|_| failure("Invalid OneDrive item address"))?;
				let (drive, item): (String, String) = serde_json::from_slice(&bytes)
					.map_err(|_| failure("Invalid OneDrive item address"))?;
				if [&drive, &item].iter().any(|id| {
					id.is_empty()
						|| !id
							.bytes()
							.all(|byte| byte.is_ascii_alphanumeric() || b"_-!:".contains(&byte))
				}) {
					return Err(failure("Invalid OneDrive item address"));
				}
				segments
					.push("drives")
					.push(&drive)
					.push("items")
					.push(&item);
			} else if id == "root" {
				segments.push("me").push("drive").push("root");
			} else {
				segments.push("me").push("drive").push("items").push(id);
			}
			if !suffix.is_empty() {
				segments.push(suffix);
			}
		}
		Ok(url)
	}
	async fn json(&self, url: url::Url) -> Result<Value, VolumeError> {
		let response = self
			.client
			.get(url)
			.bearer_auth(self.access_token().await?)
			.send()
			.await
			.map_err(|_| failure("Cloud metadata request failed"))?;
		if response.status() == reqwest::StatusCode::NOT_FOUND {
			return Err(VolumeError::NotFound(
				"Cloud item was moved or deleted".into(),
			));
		}
		if !response.status().is_success() {
			return Err(failure(
				"Cloud metadata access was declined; check account permissions",
			));
		}
		response
			.json()
			.await
			.map_err(|_| failure("Cloud provider returned invalid metadata"))
	}
	async fn item(&self, path: &Path) -> Result<Value, VolumeError> {
		let mut url = self.item_url(path, "")?;
		if self.service == CloudServiceType::GoogleDrive {
			url.query_pairs_mut()
				.append_pair(
					"fields",
					"id,name,mimeType,size,modifiedTime,createdTime,webViewLink",
				)
				.append_pair("supportsAllDrives", "true");
		}
		if self.service == CloudServiceType::OneDrive {
			url.query_pairs_mut().append_pair("$select","id,name,size,folder,file,remoteItem,parentReference,lastModifiedDateTime,createdDateTime");
		}
		self.json(url).await
	}
	async fn content(
		&self,
		path: &Path,
		range: Option<Range<u64>>,
	) -> Result<reqwest::Response, VolumeError> {
		let mut url = self.item_url(
			path,
			if self.service == CloudServiceType::GoogleDrive {
				""
			} else {
				"content"
			},
		)?;
		if self.service == CloudServiceType::GoogleDrive {
			url.query_pairs_mut()
				.append_pair("alt", "media")
				.append_pair("supportsAllDrives", "true");
		}
		let ranged = range.is_some();
		let mut request = self
			.downloads
			.get(url)
			.bearer_auth(self.access_token().await?);
		if let Some(range) = range {
			if range.end <= range.start {
				return Err(failure("Invalid read range"));
			}
			request = request.header(
				reqwest::header::RANGE,
				format!("bytes={}-{}", range.start, range.end - 1),
			);
		}
		let response = request
			.send()
			.await
			.map_err(|_| failure("Cloud file could not be downloaded"))?;
		if !response.status().is_success()
			|| (ranged && response.status() != reqwest::StatusCode::PARTIAL_CONTENT)
		{
			return Err(failure(
				"Cloud file download was declined or the requested range was ignored",
			));
		}
		Ok(response)
	}
}

fn timestamp(value: &Value) -> Option<SystemTime> {
	chrono::DateTime::parse_from_rfc3339(value.as_str()?)
		.ok()
		.map(SystemTime::from)
}
fn raw_entry(service: CloudServiceType, item: &Value) -> Result<RawDirEntry, VolumeError> {
	let display_name = item["name"].as_str();
	let item = if service == CloudServiceType::OneDrive {
		item.get("remoteItem").unwrap_or(item)
	} else {
		item
	};
	let id = item["id"]
		.as_str()
		.filter(|id| !id.is_empty())
		.ok_or_else(|| failure("Cloud item has no identity"))?;
	if !id
		.bytes()
		.all(|byte| byte.is_ascii_alphanumeric() || b"_-!:".contains(&byte))
	{
		return Err(failure("Provider returned an invalid item identity"));
	}
	let name = display_name
		.or_else(|| item["name"].as_str())
		.ok_or_else(|| failure("Cloud item has no name"))?;
	let address = if service == CloudServiceType::OneDrive {
		if let Some(drive) = item["parentReference"]["driveId"].as_str() {
			let pair = serde_json::to_vec(&(drive, id))
				.map_err(|_| failure("Invalid OneDrive item address"))?;
			format!("sd:item:{}", URL_SAFE_NO_PAD.encode(pair))
		} else {
			id.into()
		}
	} else {
		id.into()
	};
	let folder = if service == CloudServiceType::GoogleDrive {
		item["mimeType"] == "application/vnd.google-apps.folder"
	} else {
		item.get("folder").is_some()
	};
	Ok(RawDirEntry {
		provider_id: Some(address),
		name: name.into(),
		kind: if folder {
			EntryKind::Directory
		} else {
			EntryKind::File
		},
		size: item["size"]
			.as_u64()
			.or_else(|| item["size"].as_str()?.parse().ok())
			.unwrap_or(0),
		modified: timestamp(if service == CloudServiceType::GoogleDrive {
			&item["modifiedTime"]
		} else {
			&item["lastModifiedDateTime"]
		}),
		created: timestamp(if service == CloudServiceType::GoogleDrive {
			&item["createdTime"]
		} else {
			&item["createdDateTime"]
		}),
		accessed: None,
		inode: None,
		permissions: None,
		uid: None,
		gid: None,
		link_target: None,
		etag: None,
	})
}

#[async_trait]
impl VolumeBackend for DirectBackend {
	async fn read_dir(&self, path: &Path) -> Result<Vec<RawDirEntry>, VolumeError> {
		if let Some(bucket) = &self.bucket {
			return bucket.read_dir(path).await;
		}
		if self.service == CloudServiceType::GoogleDrive
			&& path.to_str().unwrap_or("").trim_matches('/').is_empty()
		{
			self.item(Path::new("/")).await?;
			return [
				("sd:my-drive", "My Drive"),
				("sd:shared-with-me", "Shared with me"),
				("sd:shared-drives", "Shared drives"),
			]
			.into_iter()
			.map(|(id, name)| {
				raw_entry(
					self.service,
					&serde_json::json!({"id":id,"name":name,"mimeType":"application/vnd.google-apps.folder"}),
				)
			})
			.collect();
		}
		let drive_listing = self.service == CloudServiceType::GoogleDrive
			&& self.item_id(path)? == "sd:shared-drives";
		let mut url = if drive_listing {
			let mut url = url::Url::parse(&format!("{}drives", self.api_base))
				.map_err(|_| failure("Invalid provider endpoint"))?;
			url.query_pairs_mut()
				.append_pair("fields", "nextPageToken,drives(id,name)")
				.append_pair("pageSize", "100");
			url
		} else if self.service == CloudServiceType::GoogleDrive {
			let mut url = url::Url::parse(&format!("{}files", self.api_base))
				.map_err(|_| failure("Invalid provider endpoint"))?;
			url.query_pairs_mut()
				.append_pair(
					"q",
					&if self.item_id(path)? == "sd:shared-with-me" {
						"sharedWithMe and trashed = false".into()
					} else {
						format!("'{}' in parents and trashed = false", self.item_id(path)?)
					},
				)
				.append_pair(
					"fields",
					"nextPageToken,files(id,name,mimeType,size,modifiedTime,createdTime)",
				)
				.append_pair("pageSize", "1000")
				.append_pair("supportsAllDrives", "true")
				.append_pair("includeItemsFromAllDrives", "true");
			url
		} else {
			let mut url = self.item_url(path, "children")?;
			url.query_pairs_mut()
				.append_pair(
					"$select",
					"id,name,size,folder,file,remoteItem,parentReference,lastModifiedDateTime,createdDateTime",
				)
				.append_pair("$top", "200");
			url
		};
		let original = url.clone();
		let mut entries = Vec::new();
		let mut seen_pages = std::collections::HashSet::new();
		loop {
			if !seen_pages.insert(url.as_str().to_owned()) {
				return Err(failure("Provider repeated a listing page"));
			}
			let body = self.json(url).await?;
			let values = body[if drive_listing {
				"drives"
			} else if self.service == CloudServiceType::GoogleDrive {
				"files"
			} else {
				"value"
			}]
			.as_array()
			.ok_or_else(|| failure("Invalid cloud folder listing"))?;
			for item in values {
				if drive_listing {
					let mut item = item.clone();
					item["mimeType"] = "application/vnd.google-apps.folder".into();
					entries.push(raw_entry(self.service, &item)?);
				} else {
					entries.push(raw_entry(self.service, item)?);
				}
			}
			if entries.len() > 100_000 {
				return Err(failure("This cloud folder is too large for the current browser; choose a smaller folder"));
			}
			if self.service == CloudServiceType::GoogleDrive {
				let Some(next) = body["nextPageToken"]
					.as_str()
					.filter(|next| !next.is_empty())
				else {
					break;
				};
				url = original.clone();
				url.query_pairs_mut().append_pair("pageToken", next);
			} else {
				let Some(next) = body["@odata.nextLink"].as_str() else {
					break;
				};
				url = url::Url::parse(next).map_err(|_| failure("Invalid provider page URL"))?;
				if url.scheme() != "https"
					|| url.host_str() != Some("graph.microsoft.com")
					|| !url.path().starts_with("/v1.0/")
				{
					return Err(failure("Provider returned an unexpected page origin"));
				}
			}
		}
		Ok(entries)
	}
	async fn metadata(&self, path: &Path) -> Result<RawMetadata, VolumeError> {
		if let Some(bucket) = &self.bucket {
			return bucket.metadata(path).await;
		}
		let entry = raw_entry(self.service, &self.item(path).await?)?;
		Ok(RawMetadata {
			kind: entry.kind,
			size: entry.size,
			modified: entry.modified,
			created: entry.created,
			accessed: None,
			inode: None,
			permissions: None,
			uid: None,
			gid: None,
			link_target: None,
		})
	}
	async fn file_name(&self, path: &Path) -> Result<String, VolumeError> {
		if let Some(bucket) = &self.bucket {
			return bucket.file_name(path).await;
		}
		self.item(path).await?["name"]
			.as_str()
			.map(str::to_owned)
			.ok_or_else(|| failure("Cloud file has no name"))
	}
	async fn web_view(&self, path: &Path) -> Result<Option<String>, VolumeError> {
		if self.service != CloudServiceType::GoogleDrive {
			return Ok(None);
		}
		let item = self.item(path).await?;
		if item["mimeType"].as_str().is_some_and(|mime| {
			mime.starts_with("application/vnd.google-apps.")
				&& mime != "application/vnd.google-apps.folder"
		}) {
			let url = item["webViewLink"]
				.as_str()
				.ok_or_else(|| failure("This Google document has no web viewer"))?;
			let parsed =
				url::Url::parse(url).map_err(|_| failure("Invalid Google document viewer"))?;
			if parsed.scheme() != "https"
				|| !matches!(
					parsed.host_str(),
					Some("docs.google.com" | "drive.google.com")
				) {
				return Err(failure("Unexpected Google document viewer"));
			}
			return Ok(Some(url.into()));
		}
		Ok(None)
	}
	async fn stream_read(
		&self,
		path: &Path,
	) -> Result<BoxStream<'static, Result<Bytes, VolumeError>>, VolumeError> {
		if let Some(bucket) = &self.bucket {
			let etag = bucket
				.entity_tag(path)
				.await?
				.ok_or_else(|| failure("Object has no version tag for a safe download"))?;
			return bucket.stream_if_match(path, &etag).await;
		}
		Ok(self
			.content(path, None)
			.await?
			.bytes_stream()
			.map(|chunk| chunk.map_err(|_| failure("Cloud download was interrupted")))
			.boxed())
	}
	async fn read(&self, path: &Path) -> Result<Bytes, VolumeError> {
		if let Some(bucket) = &self.bucket {
			return bucket.read(path).await;
		}
		if self.metadata(path).await?.size > 16 * 1024 * 1024 {
			return Err(failure("Use streaming to open large cloud files"));
		}
		bounded_bytes(self.content(path, None).await?, 16 * 1024 * 1024).await
	}
	async fn read_range(&self, path: &Path, range: Range<u64>) -> Result<Bytes, VolumeError> {
		if range.end.saturating_sub(range.start) > 16 * 1024 * 1024 {
			return Err(failure("Cloud read range is too large"));
		}
		if let Some(bucket) = &self.bucket {
			return bucket.read_range(path, range).await;
		}
		let maximum = range.end.saturating_sub(range.start);
		bounded_bytes(self.content(path, Some(range)).await?, maximum).await
	}
	async fn exists(&self, path: &Path) -> Result<bool, VolumeError> {
		match self.metadata(path).await {
			Ok(_) => Ok(true),
			Err(VolumeError::NotFound(_)) => Ok(false),
			Err(error) => Err(error),
		}
	}
	async fn write(&self, _: &Path, _: Bytes) -> Result<(), VolumeError> {
		Err(read_only())
	}
	async fn delete(&self, _: &Path) -> Result<(), VolumeError> {
		Err(read_only())
	}
	async fn create_directory(&self, _: &Path, _: bool) -> Result<(), VolumeError> {
		Err(read_only())
	}
	fn is_local(&self) -> bool {
		false
	}
	fn backend_type(&self) -> BackendType {
		BackendType::Cloud(self.service)
	}
}

async fn bounded_bytes(response: reqwest::Response, maximum: u64) -> Result<Bytes, VolumeError> {
	let mut stream = response.bytes_stream();
	let mut bytes = BytesMut::new();
	while let Some(chunk) = stream.next().await {
		let chunk = chunk.map_err(|_| failure("Cloud read was interrupted"))?;
		if (bytes.len() as u64).saturating_add(chunk.len() as u64) > maximum {
			return Err(failure("Cloud read exceeded the requested size limit"));
		}
		bytes.extend_from_slice(&chunk);
	}
	Ok(bytes.freeze())
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn drive_duplicate_names_keep_distinct_provider_ids() {
		let a = raw_entry(
			CloudServiceType::GoogleDrive,
			&serde_json::json!({"id":"one","name":"same.txt","size":"42","mimeType":"text/plain"}),
		)
		.unwrap();
		let b = raw_entry(
			CloudServiceType::GoogleDrive,
			&serde_json::json!({"id":"two","name":"same.txt","size":"42","mimeType":"text/plain"}),
		)
		.unwrap();
		assert_eq!(a.name, b.name);
		assert_ne!(a.provider_id, b.provider_id);
		assert_eq!(a.size, 42);
	}
	#[test]
	fn onedrive_folders_and_dates_are_metadata_only() {
		let a=raw_entry(CloudServiceType::OneDrive,&serde_json::json!({"id":"item!42","name":"NAS notes","folder":{},"lastModifiedDateTime":"2026-01-01T00:00:00Z"})).unwrap();
		assert_eq!(a.kind, EntryKind::Directory);
		assert!(a.modified.is_some());
		assert!(!MICROSOFT_SCOPE.contains("Write"));
	}
	#[tokio::test(flavor = "multi_thread")]
	async fn cloud_refresh_is_serialized_and_persists_rotated_tokens() {
		use crate::{crypto::key_manager::KeyManager, infra::db::Database};
		use axum::{extract::Form, routing::post, Json, Router};
		use std::{
			collections::HashMap,
			sync::atomic::{AtomicUsize, Ordering},
		};
		let temporary = tempfile::tempdir().unwrap();
		let key = Arc::new(
			KeyManager::new_with_fallback(
				temporary.path().to_path_buf(),
				Some(temporary.path().join("device-key")),
			)
			.unwrap(),
		);
		let db = Arc::new(
			Database::create(&temporary.path().join("cloud.db"))
				.await
				.unwrap(),
		);
		db.migrate().await.unwrap();
		let library = Uuid::new_v4();
		let manager = Arc::new(CloudCredentialManager::new(key, db, library));
		let count = Arc::new(AtomicUsize::new(0));
		let counted = count.clone();
		let router=Router::new().route("/token",post(move|Form(form):Form<HashMap<String,String>>|{let count=counted.clone();async move{
			assert_eq!(form.get("grant_type").map(String::as_str),Some("refresh_token"));
			assert_eq!(form.get("scope").map(String::as_str),Some("Files.Read offline_access"));
			assert!(!form.contains_key("client_secret"));
			count.fetch_add(1,Ordering::SeqCst);
			Json(serde_json::json!({"access_token":"new-access","refresh_token":"rotated-refresh","token_type":"Bearer","expires_in":3600}))
		}}));
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let endpoint = format!("http://{}/token", listener.local_addr().unwrap());
		let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
		let credential = CloudCredential::new_oauth(
			CloudServiceType::OneDrive,
			"expired-access".into(),
			"old-refresh".into(),
			"fixture-client".into(),
			String::new(),
			Some(chrono::Utc::now() - chrono::Duration::seconds(1)),
		);
		manager
			.store_credential(library, "fixture-connection", &credential)
			.await
			.unwrap();
		let mut backend = DirectBackend::new(
			manager.clone(),
			library,
			"fixture-connection".into(),
			credential,
			&serde_json::json!({}),
		)
		.await
		.unwrap();
		backend.client = reqwest::Client::new();
		backend.token_url = endpoint;
		let backend = Arc::new(backend);
		let tokens = futures::future::join_all((0..8).map(|_| backend.access_token())).await;
		assert!(tokens
			.into_iter()
			.all(|token| token.unwrap() == "new-access"));
		assert_eq!(count.load(Ordering::SeqCst), 1);
		let restored = manager
			.get_credential(library, "fixture-connection")
			.await
			.unwrap();
		assert!(
			matches!(&restored.data,CredentialData::OAuth{refresh_token,..}if refresh_token=="rotated-refresh")
		);
		let mut restarted = DirectBackend::new(
			manager,
			library,
			"fixture-connection".into(),
			restored,
			&serde_json::json!({}),
		)
		.await
		.unwrap();
		restarted.client = reqwest::Client::new();
		assert_eq!(restarted.access_token().await.unwrap(), "new-access");
		assert_eq!(count.load(Ordering::SeqCst), 1);
		assert!(matches!(
			backend.write(Path::new("file"), Bytes::new()).await,
			Err(VolumeError::ReadOnly(_))
		));
		assert!(matches!(
			backend.delete(Path::new("file")).await,
			Err(VolumeError::ReadOnly(_))
		));
		assert!(matches!(
			backend.create_directory(Path::new("folder"), false).await,
			Err(VolumeError::ReadOnly(_))
		));
		server.abort();
	}
}
