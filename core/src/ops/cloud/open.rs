//! Materialize only a file the user explicitly opens; never prefetch a folder.

use crate::{
	context::CoreContext,
	domain::SdPath,
	infra::{
		api::SessionContext,
		query::{LibraryQuery, QueryError, QueryResult},
	},
	ops::indexing::state::EntryKind,
};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
	path::{Path, PathBuf},
	sync::{Arc, OnceLock},
	time::{Duration, SystemTime},
};
use tokio::{io::AsyncWriteExt, sync::Semaphore};
use uuid::Uuid;

const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_CACHE: u64 = 2 * 1024 * 1024 * 1024;
static OPENS: OnceLock<Semaphore> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudOpenInput {
	pub path: SdPath,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub enum CloudOpenOutput {
	Local { path: PathBuf },
	Web { url: String },
}
pub struct CloudOpenQuery {
	input: CloudOpenInput,
}
impl LibraryQuery for CloudOpenQuery {
	type Input = CloudOpenInput;
	type Output = CloudOpenOutput;
	fn from_input(input: Self::Input) -> QueryResult<Self> {
		Ok(Self { input })
	}
	async fn execute(
		self,
		context: Arc<CoreContext>,
		session: SessionContext,
	) -> QueryResult<Self::Output> {
		let library_id = session
			.current_library_id
			.ok_or_else(|| QueryError::InvalidInput("Choose a library first".into()))?;
		let library = context
			.libraries()
			.await
			.get_library(library_id)
			.await
			.ok_or_else(|| QueryError::InvalidInput("Library is not open".into()))?;
		let path = self
			.input
			.path
			.cloud_path()
			.ok_or_else(|| QueryError::InvalidInput("Expected a cloud file".into()))?;
		if path.split('/').any(|part| part == "." || part == "..") || path.contains('\0') {
			return Err(QueryError::InvalidInput(
				"Invalid cloud file address".into(),
			));
		}
		let volume = context
			.volume_manager
			.resolve_volume_for_sdpath(&self.input.path, &library)
			.await
			.map_err(|_| QueryError::Internal("Could not find cloud connection".into()))?
			.ok_or_else(|| QueryError::InvalidInput("Cloud connection is unavailable".into()))?;
		if volume.library_id != Some(library_id)
			|| !super::direct_config(volume.cloud_config.as_ref())
			|| !context
				.volume_manager
				.is_volume_tracked(&library, &volume.fingerprint)
				.await
				.map_err(|_| QueryError::Internal("Could not check cloud connection".into()))?
		{
			return Err(QueryError::InvalidInput(
				"Cloud connection does not belong to this library".into(),
			));
		}
		let backend = volume
			.backend
			.ok_or_else(|| QueryError::InvalidInput("Reconnect this account first".into()))?;
		let path = Path::new(path);
		let metadata = backend.metadata(path).await.map_err(open_error)?;
		if metadata.kind == EntryKind::Directory {
			return Err(QueryError::InvalidInput("Choose a file to open".into()));
		}
		if let Some(url) = backend.web_view(path).await.map_err(open_error)? {
			return Ok(CloudOpenOutput::Web { url });
		}
		if metadata.size > MAX_FILE {
			return Err(QueryError::InvalidInput("This preview can open cloud files up to 512 MiB; use the provider's application for larger files".into()));
		}
		let _permit = OPENS
			.get_or_init(|| Semaphore::new(1))
			.acquire()
			.await
			.map_err(|_| QueryError::Internal("Cloud opener stopped".into()))?;
		let cache = context.data_dir.join("cloud-open-cache");
		tokio::fs::create_dir_all(&cache)
			.await
			.map_err(|_| QueryError::Internal("Could not create cloud cache".into()))?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			tokio::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o700))
				.await
				.map_err(|_| QueryError::Internal("Could not protect cloud cache".into()))?;
		}
		prune(&cache, metadata.size)
			.await
			.map_err(|_| QueryError::Internal("Cloud cache is full or cannot be cleaned".into()))?;
		let filename = cache_name(&backend.file_name(path).await.map_err(open_error)?);
		let final_path = cache.join(format!("{}-{filename}", Uuid::new_v4()));
		let temp_cache = cache.clone();
		let temporary =
			tokio::task::spawn_blocking(move || tempfile::NamedTempFile::new_in(temp_cache))
				.await
				.map_err(|_| QueryError::Internal("Could not create cloud download".into()))?
				.map_err(|_| QueryError::Internal("Could not create cloud download".into()))?;
		let (file, temporary) = temporary.into_parts();
		let mut file = tokio::fs::File::from_std(file);
		let download = async {
			let mut stream = backend.stream_read(path).await.map_err(open_error)?;
			let mut bytes = 0u64;
			while let Some(chunk) = stream.try_next().await.map_err(open_error)? {
				bytes = bytes
					.checked_add(chunk.len() as u64)
					.ok_or_else(|| QueryError::Internal("Cloud file is too large".into()))?;
				if bytes > MAX_FILE {
					return Err(QueryError::InvalidInput(
						"Cloud file exceeds the 512 MiB download limit".into(),
					));
				}
				file.write_all(&chunk).await.map_err(|_| {
					QueryError::Internal("Could not write cloud cache; check disk space".into())
				})?;
			}
			if bytes != metadata.size {
				return Err(QueryError::Internal(
					"Cloud file changed during download; retry opening it".into(),
				));
			}
			file.sync_all()
				.await
				.map_err(|_| QueryError::Internal("Could not finish cloud download".into()))?;
			Ok::<(), QueryError>(())
		};
		tokio::time::timeout(Duration::from_secs(180), download)
			.await
			.map_err(|_| {
				QueryError::Internal("Cloud download took too long; retry opening it".into())
			})??;
		drop(file);
		tokio::fs::rename(&temporary, &final_path)
			.await
			.map_err(|_| QueryError::Internal("Could not finish cloud download".into()))?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			tokio::fs::set_permissions(&final_path, std::fs::Permissions::from_mode(0o400))
				.await
				.map_err(|_| {
					QueryError::Internal("Could not protect the cached cloud file".into())
				})?;
		}
		Ok(CloudOpenOutput::Local { path: final_path })
	}
}
fn open_error(_: crate::volume::error::VolumeError) -> QueryError {
	QueryError::Internal(
		"Cloud file could not be opened; check the account connection and its permissions".into(),
	)
}
fn cache_name(name: &str) -> String {
	let mut name: String = name
		.chars()
		.take(160)
		.map(|c| {
			if c == '/' || c == '\\' || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect();
	while name.len() > 180 {
		name.pop();
	}
	if name.is_empty() || name == "." || name == ".." {
		"cloud-file".into()
	} else {
		name
	}
}
async fn prune(cache: &Path, reserve: u64) -> std::io::Result<()> {
	let mut directory = tokio::fs::read_dir(cache).await?;
	let mut files = Vec::new();
	let mut total = 0u64;
	while let Some(entry) = directory.next_entry().await? {
		if !entry.file_type().await?.is_file() {
			continue;
		}
		let metadata = entry.metadata().await?;
		total = total.saturating_add(metadata.len());
		files.push((
			metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
			metadata.len(),
			entry.path(),
		));
	}
	files.sort_by_key(|file| file.0);
	for (modified, size, path) in files {
		if total.saturating_add(reserve) > MAX_CACHE
			|| modified
				.elapsed()
				.is_ok_and(|age| age > Duration::from_secs(7 * 86400))
		{
			tokio::fs::remove_file(path).await?;
			total = total.saturating_sub(size);
		}
	}
	Ok(())
}
crate::register_library_query!(CloudOpenQuery, "cloud.open");

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn cache_filenames_cannot_escape_the_cache() {
		for name in ["../secret", "/tmp/file", "..", ".", "a\\b", "a\0b"] {
			let result = cache_name(name);
			assert!(!result.contains('/'));
			assert!(!result.contains('\\'));
			assert_ne!(result, "..");
			assert!(!result.contains('\0'));
		}
	}
}
