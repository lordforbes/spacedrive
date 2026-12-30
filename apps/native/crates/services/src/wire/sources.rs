//! Sources.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Op;

/// Mirrors `sd_core::ops::sources::list::ListSourcesInput`. Answers
/// `Vec<SourceInfo>`.
#[derive(Debug, Clone, Serialize)]
pub struct ListSourcesInput {
	pub data_type: Option<String>,
	pub include_hidden: bool,
}

impl Op for ListSourcesInput {
	const METHOD: &'static str = "query:sources.list";
}

/// Mirrors `sd_core::ops::sources::list::SourceInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
	pub id: Uuid,
	pub name: String,
	pub data_type: String,
	pub adapter_id: Option<String>,
	pub item_count: i64,
	pub status: String,
	pub root: Option<String>,
	pub volume_uuid: Option<Uuid>,
	pub attached: bool,
}

/// Mirrors the existing `sources.track` input. This Mac preview captures names
/// and metadata first; it keeps the catalog in the library and does not read
/// every file for content identification when adding a NAS or cloud folder.
#[derive(Debug, Clone, Serialize)]
pub struct TrackSourceInput {
	pub path: std::path::PathBuf,
	pub name: Option<String>,
	pub overrides: SourceAddOverrides,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceAddOverrides {
	pub placement: StorePlacement,
	pub keep_offline_copy: bool,
	pub unfiltered: bool,
	pub identify_content: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorePlacement {
	InLibrary,
	OnSource,
}

impl TrackSourceInput {
	pub fn metadata_only(path: std::path::PathBuf) -> Self {
		Self {
			path,
			name: None,
			overrides: SourceAddOverrides {
				placement: StorePlacement::InLibrary,
				keep_offline_copy: true,
				unfiltered: false,
				identify_content: false,
			},
		}
	}
}

impl Op for TrackSourceInput {
	const METHOD: &'static str = "action:sources.track.input";
}

/// Only the fields consumed by the preview. The daemon also reports catalog
/// placement, effective capture settings and whether it reused a catalog.
#[derive(Debug, Clone, Deserialize)]
pub struct TrackSourceOutput {
	pub id: Uuid,
	pub root: std::path::PathBuf,
	pub name: String,
	pub job_id: Option<Uuid>,
}
