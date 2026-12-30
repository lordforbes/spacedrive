//! Direct, metadata-only cloud browsing. No source walk or object read is queued.

use super::{encode_cursor, row_key, DirectoryListingInput, DirectoryListingOutput, RowKey};
use crate::{
	context::CoreContext,
	domain::{
		file::{EntryKind, File},
		SdPath,
	},
	infra::query::{QueryError, QueryResult},
	library::Library,
	volume::backend::{RawDirEntry, VolumeBackend},
};
use std::{path::Path, time::Duration};

pub(super) async fn list(
	context: &CoreContext,
	library: &Library,
	input: &DirectoryListingInput,
	after: Option<&RowKey>,
) -> QueryResult<DirectoryListingOutput> {
	let volume = context
		.volume_manager
		.resolve_volume_for_sdpath(&input.path, library)
		.await
		.map_err(|_| QueryError::Internal("Cloud connection could not be resolved".into()))?
		.ok_or_else(|| QueryError::InvalidInput("Cloud connection is not available".into()))?;
	if volume.library_id != Some(library.id())
		|| !context
			.volume_manager
			.is_volume_tracked(library, &volume.fingerprint)
			.await
			.map_err(|_| QueryError::Internal("Cloud connection could not be checked".into()))?
	{
		return Err(QueryError::InvalidInput(
			"Cloud connection does not belong to this library".into(),
		));
	}
	let backend = volume
		.backend
		.as_deref()
		.filter(|backend| !backend.is_local())
		.ok_or_else(|| {
			QueryError::InvalidInput("Cloud connection needs to be reconnected".into())
		})?;
	list_with_backend(backend, input, after).await
}

async fn list_with_backend(
	backend: &dyn VolumeBackend,
	input: &DirectoryListingInput,
	after: Option<&RowKey>,
) -> QueryResult<DirectoryListingOutput> {
	let path = input
		.path
		.cloud_path()
		.ok_or_else(|| QueryError::InvalidInput("Expected a cloud path".into()))?;
	validate_path(path)?;
	let entries = tokio::time::timeout(Duration::from_secs(30), backend.read_dir(Path::new(path)))
		.await
		.map_err(|_| {
			QueryError::Internal("Cloud folder took too long to respond; retry the listing".into())
		})?
		.map_err(|_| {
			QueryError::Internal(
				"Cloud folder could not be read; check the connection and its permissions".into(),
			)
		})?;
	page(input, after, entries)
}

fn validate_path(path: &str) -> QueryResult<()> {
	if path.contains('\0') || path.split('/').any(|part| part == "." || part == "..") {
		return Err(QueryError::InvalidInput("Invalid cloud folder path".into()));
	}
	Ok(())
}

fn page(
	input: &DirectoryListingInput,
	after: Option<&RowKey>,
	entries: Vec<RawDirEntry>,
) -> QueryResult<DirectoryListingOutput> {
	let mut rows = Vec::with_capacity(entries.len());
	for entry in entries {
		if entry.name.is_empty()
			|| (entry.provider_id.is_none() && entry.name.contains('/'))
			|| entry.name.contains('\0')
			|| entry.name == "."
			|| entry.name == ".."
		{
			return Err(QueryError::Internal(
				"Cloud provider returned an invalid entry name".into(),
			));
		}
		if !input.include_hidden.unwrap_or(false) && entry.name.starts_with('.') {
			continue;
		}
		let directory = entry.kind == crate::ops::indexing::state::EntryKind::Directory;
		let modified = entry.modified.map(chrono::DateTime::<chrono::Utc>::from);
		let key = row_key(
			input.sort_by,
			input.folders_first.unwrap_or(false),
			directory,
			&display_name(&entry.name, directory),
			entry.size,
			Some(modified.map_or(0, |date| date.timestamp())),
			None,
			entry
				.provider_id
				.clone()
				.unwrap_or_else(|| entry.name.clone()),
		);
		rows.push((key, entry));
	}
	rows.sort_unstable_by(|left, right| left.0.cmp(&right.0));
	let total_count = u32::try_from(rows.len())
		.map_err(|_| QueryError::Internal("Cloud folder is too large".into()))?;
	let start = rows.partition_point(|(key, _)| after.is_some_and(|after| key <= after));
	let start = start
		.saturating_add(input.offset.unwrap_or(0) as usize)
		.min(rows.len());
	let limit = input.limit.unwrap_or(1000).clamp(1, 10_000) as usize;
	let end = start.saturating_add(limit).min(rows.len());
	let has_more = end < rows.len();
	let next = has_more.then(|| encode_cursor(&rows[end - 1].0, input));
	let files = rows
		.into_iter()
		.skip(start)
		.take(limit)
		.map(|(_, entry)| remote_file(&input.path, entry))
		.collect();
	Ok(DirectoryListingOutput {
		files,
		total_count,
		has_more,
		overlay: Vec::new(),
		awaiting_permission: false,
		next,
	})
}

fn display_name(name: &str, directory: bool) -> String {
	if directory {
		return name.into();
	}
	let suffix = Path::new(name)
		.extension()
		.and_then(|extension| extension.to_str())
		.map(|extension| format!(".{extension}"));
	suffix
		.and_then(|suffix| name.strip_suffix(&suffix))
		.unwrap_or(name)
		.into()
}

fn remote_file(parent: &SdPath, entry: RawDirEntry) -> File {
	let directory = entry.kind == crate::ops::indexing::state::EntryKind::Directory;
	let component = entry.provider_id.as_deref().unwrap_or(&entry.name);
	let path = parent.join(component);
	let mut file = File::planned(path, entry.size, directory);
	if let (Some((service, connection)), Some(item)) =
		(parent.cloud_identity(), entry.provider_id.as_ref())
	{
		file.id = uuid::Uuid::new_v5(
			&uuid::Uuid::NAMESPACE_URL,
			format!("{}://{}/item/{}", service.scheme(), connection, item).as_bytes(),
		);
	}
	file.name = display_name(&entry.name, directory);
	file.extension = (!directory)
		.then(|| {
			Path::new(&entry.name)
				.extension()
				.map(|value| value.to_string_lossy().to_lowercase())
		})
		.flatten();
	file.kind = if directory {
		EntryKind::Directory
	} else {
		EntryKind::File
	};
	file.content_kind = if directory {
		crate::domain::content_identity::ContentKind::Unknown
	} else {
		crate::filetype::FileTypeRegistry::current().identify_by_extension(Path::new(&entry.name))
	};
	file.created_at = entry
		.created
		.map(chrono::DateTime::from)
		.unwrap_or(chrono::DateTime::UNIX_EPOCH);
	file.modified_at = entry
		.modified
		.map(chrono::DateTime::from)
		.unwrap_or(chrono::DateTime::UNIX_EPOCH);
	file.accessed_at = entry.accessed.map(chrono::DateTime::from);
	file
}

#[cfg(test)]
mod tests {
	use super::super::{decode_cursor, DirectoryListingQuery, DirectorySortBy};
	use super::*;
	use crate::volume::backend::CloudServiceType;

	fn entry(name: &str, directory: bool) -> RawDirEntry {
		RawDirEntry {
			provider_id: None,
			name: name.into(),
			kind: if directory {
				crate::ops::indexing::state::EntryKind::Directory
			} else {
				crate::ops::indexing::state::EntryKind::File
			},
			size: 12,
			modified: None,
			created: None,
			accessed: None,
			inode: None,
			permissions: None,
			uid: None,
			gid: None,
			link_target: None,
			etag: None,
		}
	}
	fn input() -> DirectoryListingInput {
		let mut input =
			DirectoryListingQuery::new(SdPath::cloud(CloudServiceType::S3, "bucket".into(), ""))
				.input;
		input.limit = Some(1);
		input.sort_by = DirectorySortBy::Name;
		input
	}
	#[test]
	fn cloud_metadata_pages_keep_extensions_and_provider_identity() {
		let input = input();
		let rows = || {
			vec![
				entry("z.txt", false),
				entry("Photos", true),
				entry("a.txt", false),
				entry("a.pdf", false),
				entry(".private", false),
			]
		};
		let first = page(&input, None, rows()).unwrap();
		assert_eq!(first.total_count, 4);
		assert_eq!(first.files[0].extension.as_deref(), Some("pdf"));
		assert!(!first.files[0].is_local);
		let after = decode_cursor(first.next.as_deref().unwrap(), &input).unwrap();
		let second = page(&input, Some(&after), rows()).unwrap();
		assert_eq!(second.files[0].extension.as_deref(), Some("txt"));
		assert_ne!(first.files[0].id, second.files[0].id);
		assert_eq!(second.files[0].sd_path.cloud_path(), Some("/a.txt"));
		assert_eq!(second.files[0].modified_at, chrono::DateTime::UNIX_EPOCH);
	}
	#[test]
	fn cloud_listing_rejects_traversal_and_malformed_provider_rows() {
		for path in ["../file", "a/../b", "a/./b", "a\0b"] {
			assert!(validate_path(path).is_err());
		}
		for name in ["..", "a/b", "a\0b", ""] {
			assert!(page(&input(), None, vec![entry(name, false)]).is_err());
		}
		assert!(validate_path("/a folder/文書").is_ok());
	}

	#[test]
	fn opaque_items_preserve_literal_slashes_and_identity_across_views() {
		let mut row = entry("Folder name/文書.TXT", false);
		row.provider_id = Some("file-id".into());
		let a = remote_file(&input().path, row.clone());
		let b = remote_file(&input().path.join("another-view"), row);
		assert_eq!(a.name, "Folder name/文書");
		assert_eq!(a.extension.as_deref(), Some("txt"));
		assert_eq!(a.id, b.id);
		assert_eq!(a.sd_path.cloud_path(), Some("/file-id"));
	}

	#[tokio::test]
	async fn s3_browsing_requests_only_directory_metadata() {
		use axum::{extract::Request, http::StatusCode, routing::any, Router};
		use std::sync::{
			atomic::{AtomicUsize, Ordering},
			Arc,
		};
		let lists = Arc::new(AtomicUsize::new(0));
		let reads = Arc::new(AtomicUsize::new(0));
		let counts = (lists.clone(), reads.clone());
		let router = Router::new().fallback(any(move |request: Request| {
			let (lists, reads) = counts.clone();
			async move {
				if request.method() != "GET" || !request.uri().query().unwrap_or_default().contains("list-type=2") {
					reads.fetch_add(1, Ordering::SeqCst);
					return (StatusCode::FORBIDDEN, "object reads are forbidden in this fixture");
				}
				lists.fetch_add(1, Ordering::SeqCst);
				(StatusCode::OK, r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>bucket</Name><Prefix></Prefix><KeyCount>2</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated><Contents><Key>hello.txt</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified><ETag>&quot;fixture&quot;</ETag><Size>7</Size><StorageClass>STANDARD</StorageClass></Contents><CommonPrefixes><Prefix>photos/</Prefix></CommonPrefixes></ListBucketResult>"#)
			}
		}));
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let endpoint = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
		let backend = crate::volume::CloudBackend::new_s3(
			"bucket",
			"auto",
			"fixture",
			"fixture-secret",
			Some(endpoint),
		)
		.await
		.unwrap();
		let mut input = input();
		input.limit = Some(20);
		let output = list_with_backend(&backend, &input, None).await.unwrap();
		assert_eq!(output.total_count, 2);
		let file = output
			.files
			.iter()
			.find(|file| file.name == "hello")
			.unwrap();
		assert_eq!(file.size, 7);
		assert_eq!(file.extension.as_deref(), Some("txt"));
		assert!(output
			.files
			.iter()
			.any(|file| file.name == "photos" && file.kind == EntryKind::Directory));
		assert_eq!(lists.load(Ordering::SeqCst), 1);
		assert_eq!(reads.load(Ordering::SeqCst), 0);
		server.abort();
	}
}
