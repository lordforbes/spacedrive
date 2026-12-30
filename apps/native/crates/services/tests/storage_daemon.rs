//! Real-daemon acceptance for the Mac storage preview. Only disposable files.
//! Run with SD_TEST_DAEMON=/path/to/sd-daemon cargo test -p sd-native-services
//! --test storage_daemon -- --ignored --nocapture.
use sd_client::{daemon_socket_addr, instance_data_dir, CoreClient, DaemonRequest};
use sd_native_services::wire::{
	DirectoryListingInput, DirectorySortBy, SdPath, SearchFilesInput, SearchScope, TrackSourceInput,
};
use sd_native_services::{Client, ExplorerClient, LiveClient, SearchClient, SidebarClient};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Daemon(Child);
impl Drop for Daemon {
	fn drop(&mut self) {
		let _ = self.0.kill();
		let _ = self.0.wait();
	}
}
fn start(binary: &Path, data: &Path, instance: &str) -> Daemon {
	let log = std::fs::OpenOptions::new()
		.create(true)
		.append(true)
		.open(data.join("acceptance.log"))
		.unwrap();
	Daemon(
		Command::new(binary)
			.args(["--data-dir"])
			.arg(data)
			.args(["--instance", instance, "--no-default-sources"])
			.stdout(Stdio::from(log.try_clone().unwrap()))
			.stderr(Stdio::from(log))
			.spawn()
			.expect("start daemon"),
	)
}
async fn ready(client: &LiveClient) -> sd_native_services::Uuid {
	let deadline = Instant::now() + Duration::from_secs(90);
	loop {
		if let Ok(libraries) = client.libraries().await {
			if let Some(library) = libraries.first() {
				return library.id;
			}
		}
		assert!(Instant::now() < deadline, "daemon never opened its library");
		tokio::time::sleep(Duration::from_millis(200)).await;
	}
}
async fn stop(daemon: &mut Daemon, core: &CoreClient) {
	let _ = core.send_raw_request(&DaemonRequest::Shutdown).await;
	let deadline = Instant::now() + Duration::from_secs(20);
	while daemon.0.try_wait().unwrap().is_none() {
		assert!(Instant::now() < deadline, "daemon did not stop gracefully");
		tokio::time::sleep(Duration::from_millis(100)).await;
	}
}
fn listing(path: PathBuf) -> DirectoryListingInput {
	DirectoryListingInput {
		path: SdPath::Physical {
			device_slug: "local".into(),
			path,
		},
		limit: Some(100),
		include_hidden: Some(false),
		sort_by: DirectorySortBy::Name,
		folders_first: Some(true),
		overlay: None,
		offset: None,
		after: None,
	}
}

#[tokio::test]
#[ignore = "requires SD_TEST_DAEMON; creates only disposable sources"]
async fn two_sources_browse_search_and_survive_restart_without_changing_files() {
	let binary = PathBuf::from(std::env::var_os("SD_TEST_DAEMON").expect("set SD_TEST_DAEMON"));
	let temp = tempfile::tempdir().unwrap();
	let data = temp.path().join("data");
	std::fs::create_dir(&data).unwrap();
	// Separate sibling roots include spaces and Unicode, as real mounted shares do.
	let nas_fixture = std::env::var_os("SD_TEST_NAS_ROOT")
		.map(|path| tempfile::tempdir_in(path).expect("create disposable fixture on mounted NAS"));
	let roots = [
		temp.path().join("Local files"),
		nas_fixture.as_ref().map_or_else(
			|| temp.path().join("NAS archive é"),
			|dir| dir.path().join("NAS archive é"),
		),
	];
	for (index, root) in roots.iter().enumerate() {
		std::fs::create_dir_all(root.join("Nested folder")).unwrap();
		std::fs::write(
			root.join(format!("shared-report-{index}.txt")),
			format!("source {index}\n"),
		)
		.unwrap();
	}
	let instance = format!("da-accept-{}", std::process::id());
	let addr = daemon_socket_addr(Some(&instance)).to_string();
	assert!(
		std::net::TcpStream::connect(&addr).is_err(),
		"test instance port already in use"
	);
	let own_data = instance_data_dir(data.clone(), Some(&instance));
	let core = CoreClient::new(addr.clone(), own_data.clone());
	let client = LiveClient::new(addr, own_data);
	let mut daemon = start(&binary, &data, &instance);
	let library = ready(&client).await;
	let mut ids = Vec::new();
	for root in &roots {
		let added = client
			.track_source(library, TrackSourceInput::metadata_only(root.clone()))
			.await
			.expect("track source");
		ids.push(added.id);
		let again = client
			.track_source(library, TrackSourceInput::metadata_only(root.clone()))
			.await
			.expect("re-add same source");
		assert_eq!(added.id, again.id, "re-add must reuse the source");
	}
	let invalid = client
		.track_source(
			library,
			TrackSourceInput::metadata_only(temp.path().join("missing")),
		)
		.await;
	assert!(
		invalid.is_err(),
		"missing folder must not be reported as added"
	);
	let invalid = client
		.track_source(
			library,
			TrackSourceInput::metadata_only("relative/path".into()),
		)
		.await;
	assert!(invalid.is_err(), "relative folder must be refused");
	let deadline = Instant::now() + Duration::from_secs(90);
	loop {
		let found = client
			.files(
				library,
				SearchFilesInput::new("shared-report", SearchScope::Library),
			)
			.await
			.expect("search library");
		if found.files.len() >= 2 {
			break;
		}
		assert!(
			Instant::now() < deadline,
			"both source files must be searchable"
		);
		tokio::time::sleep(Duration::from_millis(250)).await;
	}
	for (index, root) in roots.iter().enumerate() {
		// A browse can queue its own walk even after name search is ready.
		// Wait for that asynchronous listing, while still bounding failure.
		let listing_deadline = Instant::now() + Duration::from_secs(30);
		let page = loop {
			let page = client
				.directory_listing(library, listing(root.clone()))
				.await
				.expect("browse root");
			assert!(
				!page.awaiting_permission,
				"fixture source {index} unexpectedly awaits permission"
			);
			if page.total_count == 2 {
				break page;
			}
			assert!(
				Instant::now() < listing_deadline,
				"source {index} listing never settled: count={}, path={}",
				page.total_count,
				root.display()
			);
			tokio::time::sleep(Duration::from_millis(250)).await;
		};
		assert!(page.files.iter().any(|file| file.is_dir()));
		let file = page
			.files
			.iter()
			.find(|file| !file.is_dir())
			.expect("file row");
		let path = client
			.local_path(file.sd_path.clone())
			.await
			.expect("openable local path");
		assert_eq!(
			std::fs::read_to_string(path).unwrap(),
			format!("source {index}\n")
		);
		let nested = client
			.directory_listing(library, listing(root.join("Nested folder")))
			.await
			.expect("browse child");
		assert_eq!(nested.total_count, 0);
		assert!(
			!root.join(".spacedrive").exists(),
			"catalog must stay in the library"
		);
	}
	let sources = client.sources(library).await.expect("sources");
	assert!(ids.iter().all(|id| sources.iter().any(|s| s.id == *id)));
	stop(&mut daemon, &core).await;
	drop(daemon);
	let mut daemon = start(&binary, &data, &instance);
	assert_eq!(ready(&client).await, library);
	let sources = client.sources(library).await.expect("restored sources");
	assert!(
		ids.iter().all(|id| sources.iter().any(|s| s.id == *id)),
		"registrations must persist"
	);
	for (index, root) in roots.iter().enumerate() {
		assert_eq!(
			std::fs::read_to_string(root.join(format!("shared-report-{index}.txt"))).unwrap(),
			format!("source {index}\n")
		);
	}
	stop(&mut daemon, &core).await;
}
