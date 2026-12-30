//! Direct cloud setup and explicitly opened files, mirrored from sd-core.
use super::{Op, SdPath};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSetupInput {}
impl Op for CloudSetupInput {
	const METHOD: &'static str = "action:cloud.setup.input";
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSetupOutput {
	pub url: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudOpenInput {
	pub path: SdPath,
}
impl Op for CloudOpenInput {
	const METHOD: &'static str = "query:cloud.open";
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloudOpenOutput {
	Local { path: PathBuf },
	Web { url: String },
}
