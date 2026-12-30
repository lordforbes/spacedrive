//! Reading folders and files.

use std::path::PathBuf;

use async_trait::async_trait;
use uuid::Uuid;

use super::LiveClient;
use crate::wire::{
	CloudOpenInput, CloudOpenOutput, DirectoryListingInput, DirectoryListingOutput, File,
	FileByIdQuery, LocalPathInput, LocalPathOutput, SdPath,
};

#[async_trait]
pub trait ExplorerClient: Send + Sync + 'static {
	/// Open only the selected cloud file; browsing never fetches its bytes.
	async fn cloud_open(&self, _library: Uuid, _path: SdPath) -> anyhow::Result<CloudOpenOutput> {
		anyhow::bail!("Opening cloud files is unavailable in this client")
	}

	/// One page of a folder, `files.directory_listing`.
	async fn directory_listing(
		&self,
		library: Uuid,
		input: DirectoryListingInput,
	) -> anyhow::Result<DirectoryListingOutput>;
	/// A file by its id, `files.by_id`; `None` when the library has none.
	async fn by_id(&self, library: Uuid, file_id: Uuid) -> anyhow::Result<Option<File>>;
	/// Where a path lives on this machine's disk, `files.local_path`.
	async fn local_path(&self, path: SdPath) -> anyhow::Result<PathBuf>;
}

#[async_trait]
impl ExplorerClient for LiveClient {
	async fn cloud_open(&self, library: Uuid, path: SdPath) -> anyhow::Result<CloudOpenOutput> {
		self.query(&CloudOpenInput { path }, Some(library)).await
	}

	async fn directory_listing(
		&self,
		library: Uuid,
		input: DirectoryListingInput,
	) -> anyhow::Result<DirectoryListingOutput> {
		self.query(&input, Some(library)).await
	}

	async fn by_id(&self, library: Uuid, file_id: Uuid) -> anyhow::Result<Option<File>> {
		self.query(&FileByIdQuery { file_id }, Some(library)).await
	}

	async fn local_path(&self, path: SdPath) -> anyhow::Result<PathBuf> {
		let output: LocalPathOutput = self.query(&LocalPathInput { path }, None).await?;
		Ok(output.path)
	}
}
