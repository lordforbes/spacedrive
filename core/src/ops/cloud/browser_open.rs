//! Bounded, ephemeral selected-file preparation so browser requests stay short.
use super::open::{CloudOpenInput, CloudOpenOutput, CloudOpenQuery};
use crate::{
	context::CoreContext,
	infra::{
		action::{error::ActionError, LibraryAction},
		api::{Caller, SessionContext},
		query::{LibraryQuery, QueryError, QueryResult},
	},
	library::Library,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::{
	collections::HashMap,
	path::PathBuf,
	sync::{Arc, OnceLock},
	time::{Duration, Instant},
};
use tokio::sync::Mutex;
use uuid::Uuid;
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudOpenStartInput {
	pub path: crate::domain::SdPath,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudOpenTicket {
	pub ticket: Uuid,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CloudOpenState {
	Pending,
	Ready,
	Failed,
}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudOpenStatus {
	pub state: CloudOpenState,
	pub url: Option<String>,
	pub local_path: Option<PathBuf>,
	pub message: Option<String>,
}
struct Entry {
	library: Uuid,
	created: Instant,
	status: CloudOpenStatus,
}
static ENTRIES: OnceLock<Mutex<HashMap<Uuid, Entry>>> = OnceLock::new();
fn entries() -> &'static Mutex<HashMap<Uuid, Entry>> {
	ENTRIES.get_or_init(|| Mutex::new(HashMap::new()))
}
pub struct CloudOpenStartAction {
	input: CloudOpenStartInput,
}
impl LibraryAction for CloudOpenStartAction {
	type Input = CloudOpenStartInput;
	type Output = CloudOpenTicket;
	fn from_input(input: Self::Input) -> Result<Self, String> {
		if input.path.cloud_path().is_none() {
			return Err("Choose a cloud file".into());
		}
		Ok(Self { input })
	}
	async fn execute(
		self,
		library: Arc<Library>,
		context: Arc<CoreContext>,
	) -> Result<Self::Output, ActionError> {
		let mut jobs = entries().lock().await;
		jobs.retain(|_, entry| entry.created.elapsed() < Duration::from_secs(15 * 60));
		if jobs.len() >= 64
			|| jobs
				.values()
				.filter(|entry| matches!(entry.status.state, CloudOpenState::Pending))
				.count() >= 8
		{
			return Err(ActionError::InvalidInput(
				"Finish another selected-file download first".into(),
			));
		}
		let ticket = Uuid::new_v4();
		let library_id = library.id();
		jobs.insert(
			ticket,
			Entry {
				library: library_id,
				created: Instant::now(),
				status: CloudOpenStatus {
					state: CloudOpenState::Pending,
					url: None,
					local_path: None,
					message: None,
				},
			},
		);
		drop(jobs);
		let caller = Caller::current();
		tokio::spawn(caller.scope(async move {
			let operation = async { match CloudOpenQuery::from_input(CloudOpenInput { path: self.input.path }) {
				Ok(query) => {
					query
						.execute(
							context,
							SessionContext::for_caller(crate::device::get_current_device_id(), caller).with_library(library_id),
						)
						.await
				}
				Err(error) => Err(error),
			} };
			let result = tokio::time::timeout(Duration::from_secs(210), operation).await.unwrap_or_else(|_| Err(QueryError::Internal("Selected-file preparation timed out".into())));
			let status=match result{
    Ok(CloudOpenOutput::Local{path})=>CloudOpenStatus{state:CloudOpenState::Ready,url:None,local_path:Some(path),message:None},
    Ok(CloudOpenOutput::Web{url})=>CloudOpenStatus{state:CloudOpenState::Ready,url:Some(url),local_path:None,message:None},
    Err(_)=>CloudOpenStatus{state:CloudOpenState::Failed,url:None,local_path:None,message:Some("The selected file could not be prepared; check its size and account access".into())},
   };
			if let Some(entry) = entries().lock().await.get_mut(&ticket) {
				entry.status = status;
			}
		}));
		Ok(CloudOpenTicket { ticket })
	}
	fn action_kind(&self) -> &'static str {
		"cloud.open_start"
	}
}
crate::register_library_action!(CloudOpenStartAction, "cloud.open_start");
pub struct CloudOpenStatusQuery {
	input: CloudOpenTicket,
}
impl LibraryQuery for CloudOpenStatusQuery {
	type Input = CloudOpenTicket;
	type Output = CloudOpenStatus;
	fn from_input(input: Self::Input) -> QueryResult<Self> {
		Ok(Self { input })
	}
	async fn execute(
		self,
		_context: Arc<CoreContext>,
		session: SessionContext,
	) -> QueryResult<Self::Output> {
		let library = session
			.current_library_id
			.ok_or_else(|| QueryError::InvalidInput("Choose a library".into()))?;
		let mut jobs = entries().lock().await;
		jobs.retain(|_, entry| entry.created.elapsed() < Duration::from_secs(15 * 60));
		jobs.get(&self.input.ticket)
			.filter(|entry| entry.library == library)
			.map(|entry| entry.status.clone())
			.ok_or_else(|| {
				QueryError::InvalidInput(
					"This file-opening request expired or belongs to another library".into(),
				)
			})
	}
}
crate::register_library_query!(CloudOpenStatusQuery, "cloud.open_status");
