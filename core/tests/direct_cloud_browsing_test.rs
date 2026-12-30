//! A real setup server, library and S3 transport: metadata browsing downloads no objects.
#![cfg(unix)]
mod helpers;
use axum::{
	extract::Request,
	http::{header, StatusCode},
	response::IntoResponse,
	routing::any,
	Router,
};
use helpers::*;
use reqwest::StatusCode as ClientStatusCode;
use sd_core::{
	domain::SdPath,
	infra::{action::LibraryAction, api::SessionContext, query::LibraryQuery},
	ops::{
		cloud::{
			browser_open::{
				CloudOpenStartAction, CloudOpenStartInput, CloudOpenState, CloudOpenStatusQuery,
				CloudOpenTicket,
			},
			open::{CloudOpenInput, CloudOpenOutput, CloudOpenQuery},
			setup::{CloudSetupAction, CloudSetupInput},
		},
		files::query::DirectoryListingQuery,
	},
	volume::backend::CloudServiceType,
};
use serde_json::Value;
use std::sync::{
	atomic::{AtomicUsize, Ordering},
	Arc,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_cloud_accounts_stay_separate_and_only_opened_files_download() -> anyhow::Result<()>
{
	let lists = Arc::new(AtomicUsize::new(0));
	let reads = Arc::new(AtomicUsize::new(0));
	let mutations = Arc::new(AtomicUsize::new(0));
	let counts = (lists.clone(), reads.clone(), mutations.clone());
	let router=Router::new().fallback(any(move|request:Request|{let(lists,reads,mutations)=counts.clone();async move{
		let method=request.method().as_str();
		let host=request.headers().get(header::HOST).and_then(|value|value.to_str().ok()).unwrap_or("");
		let authorization=request.headers().get(header::AUTHORIZATION).and_then(|value|value.to_str().ok()).unwrap_or("");
		let expected=if host.starts_with("localhost:"){"Credential=fixture-b/"}else{"Credential=fixture-a/"};
		if !authorization.contains(expected){return StatusCode::FORBIDDEN.into_response();}

		if method=="GET"&&request.uri().query().unwrap_or("").contains("list-type=2"){
			lists.fetch_add(1,Ordering::SeqCst);
			return (StatusCode::OK,[(header::CONTENT_TYPE,"application/xml")],r#"<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>bucket</Name><Prefix></Prefix><KeyCount>1</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated><Contents><Key>hello.txt</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified><ETag>&quot;fixture-v1&quot;</ETag><Size>7</Size><StorageClass>STANDARD</StorageClass></Contents></ListBucketResult>"#).into_response();
		}
		if method=="HEAD"{return (StatusCode::OK,[(header::CONTENT_LENGTH,"7"),(header::ETAG,"\"fixture-v1\"")],"").into_response();}
		if method=="GET"{
			reads.fetch_add(1,Ordering::SeqCst);
			if request.headers().get(header::IF_MATCH).and_then(|value|value.to_str().ok())!=Some("\"fixture-v1\""){return StatusCode::PRECONDITION_FAILED.into_response();}
			if request.headers().contains_key(header::RANGE){return (StatusCode::PARTIAL_CONTENT,[(header::CONTENT_RANGE,"bytes 0-6/7"),(header::ETAG,"\"fixture-v1\"")],"fixture").into_response();}
			return (StatusCode::OK,[(header::ETAG,"\"fixture-v1\"")],"fixture").into_response();
		}
		mutations.fetch_add(1,Ordering::SeqCst);StatusCode::FORBIDDEN.into_response()
	}}));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
	let endpoint = format!("http://{}", listener.local_addr()?);
	let fixture = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
	let harness = IndexingHarnessBuilder::new("direct_cloud_browsing")
		.disable_watcher()
		.build()
		.await?;
	let setup = CloudSetupAction::from_input(CloudSetupInput {})
		.map_err(anyhow::Error::msg)?
		.execute(harness.library.clone(), harness.core.context.clone())
		.await?;
	let home = url::Url::parse(&setup.url)?;
	let origin = home.origin().ascii_serialization();
	let client = reqwest::Client::new();
	let response = client.get(&setup.url).send().await?;
	assert_eq!(response.status(), ClientStatusCode::OK);
	assert_eq!(
		response.headers().get("referrer-policy").unwrap(),
		"no-referrer"
	);
	assert!(response.text().await?.contains("Cloud connections"));
	let rejected = client
		.post(format!("{}/s3", setup.url))
		.header("Origin", "https://foreign.example")
		.form(&[
			("name", "invalid"),
			("bucket", "bucket"),
			("region", "auto"),
			("endpoint", endpoint.as_str()),
			("access_key_id", "fixture"),
			("secret_access_key", "fixture-secret"),
		])
		.send()
		.await?;
	assert_eq!(rejected.status(), ClientStatusCode::FORBIDDEN);
	for (name, access, endpoint) in [
		("R2 fixture account A", "fixture-a", endpoint.clone()),
		(
			"R2 fixture account B",
			"fixture-b",
			endpoint.replace("127.0.0.1", "localhost"),
		),
	] {
		let result = client
			.post(format!("{}/s3", setup.url))
			.header("Origin", &origin)
			.form(&[
				("name", name),
				("bucket", "bucket"),
				("region", "auto"),
				("endpoint", endpoint.as_str()),
				("access_key_id", access),
				("secret_access_key", "fixture-secret"),
			])
			.send()
			.await?;
		let status = result.status();
		let body = result.text().await?;
		assert_eq!(status, ClientStatusCode::OK, "{body}");
	}
	let config = harness.core.context.data_dir.join("cloud-client-config");
	tokio::fs::create_dir_all(&config).await?;
	tokio::fs::write(
		config.join("google.json"),
		br#"{"installed":{"client_id":"fixture-client","client_secret":"fixture-secret"}}"#,
	)
	.await?;
	tokio::fs::write(
		config.join("microsoft.json"),
		br#"{"client_id":"fixture-client"}"#,
	)
	.await?;
	let authorization: Value = client
		.post(format!("{}/oauth/google", setup.url))
		.header("Origin", &origin)
		.form(&[("name", "Google fixture")])
		.send()
		.await?
		.json()
		.await?;
	let auth = url::Url::parse(authorization["url"].as_str().unwrap())?;
	assert_eq!(auth.host_str(), Some("accounts.google.com"));
	let parameters: std::collections::HashMap<_, _> = auth
		.query_pairs()
		.map(|(key, value)| (key.into_owned(), value.into_owned()))
		.collect();
	assert_eq!(
		parameters["scope"],
		"https://www.googleapis.com/auth/drive.readonly"
	);
	assert_eq!(parameters["code_challenge_method"], "S256");
	assert!(!parameters.contains_key("client_secret"));
	assert_eq!(
		client
			.post(format!("{}/oauth/microsoft", setup.url))
			.header("Origin", &origin)
			.form(&[("name", "Other fixture")])
			.send()
			.await?
			.status(),
		ClientStatusCode::CONFLICT
	);
	let callback = &parameters["redirect_uri"];
	assert_eq!(
		client
			.get(callback)
			.query(&[("state", "incorrect"), ("error", "access_denied")])
			.send()
			.await?
			.status(),
		ClientStatusCode::BAD_REQUEST
	);
	let declined = client
		.get(callback)
		.query(&[
			("state", parameters["state"].as_str()),
			("error", "access_denied"),
		])
		.send()
		.await?
		.text()
		.await?;
	assert!(declined.contains("Nothing was connected"));
	let repeated = client
		.get(callback)
		.query(&[
			("state", parameters["state"].as_str()),
			("error", "access_denied"),
		])
		.send()
		.await?
		.text()
		.await?;
	assert!(repeated.contains("expired or was already completed"));
	let microsoft: Value = client
		.post(format!("{}/oauth/microsoft", setup.url))
		.header("Origin", &origin)
		.form(&[("name", "Microsoft fixture")])
		.send()
		.await?
		.json()
		.await?;
	let auth = url::Url::parse(microsoft["url"].as_str().unwrap())?;
	assert_eq!(auth.host_str(), Some("login.microsoftonline.com"));
	assert!(auth
		.query_pairs()
		.any(|(key, value)| key == "scope" && value == "Files.Read offline_access"));
	assert_eq!(
		client
			.post(format!("{}/cancel", setup.url))
			.header("Origin", &origin)
			.send()
			.await?
			.status(),
		ClientStatusCode::OK
	);
	let connections: Value = client
		.get(format!("{}/connections", setup.url))
		.send()
		.await?
		.json()
		.await?;
	assert_eq!(connections["connections"].as_array().unwrap().len(), 2);
	let volumes: Vec<_> = harness
		.core
		.context
		.volume_manager
		.get_all_volumes()
		.await
		.into_iter()
		.filter(|volume| {
			volume
				.cloud_config
				.as_ref()
				.is_some_and(|config| config["direct_version"] == 1)
		})
		.collect();
	assert_eq!(volumes.len(), 2);
	let restored = sd_core::volume::VolumeManager::new(
		sd_core::device::get_current_device_id(),
		sd_core::volume::VolumeDetectionConfig::default(),
		harness.core.context.events.clone(),
	);
	restored
		.load_cloud_volumes_from_db(
			std::slice::from_ref(&harness.library),
			harness.core.context.key_manager.clone(),
		)
		.await?;
	let restored_volumes = restored.get_all_volumes().await;
	assert_eq!(restored_volumes.len(), 2);
	for original in &volumes {
		let copy = restored.get_volume(&original.fingerprint).await.unwrap();
		assert_eq!(copy.id, original.id);
		assert_eq!(copy.cloud_identifier, original.cloud_identifier);
		assert!(copy.is_read_only);
		assert_eq!(
			copy.backend
				.as_ref()
				.unwrap()
				.read_dir(std::path::Path::new("/"))
				.await?
				.len(),
			1
		);
	}

	assert_ne!(volumes[0].fingerprint, volumes[1].fingerprint);
	assert_ne!(volumes[0].cloud_identifier, volumes[1].cloud_identifier);
	assert!(volumes.iter().all(|volume| volume.is_read_only));
	let mut session = SessionContext::device_session(
		sd_core::device::get_current_device_id(),
		sd_core::device::get_current_device_slug(),
	);
	session.current_library_id = Some(harness.library.id());
	let mut file = None;
	for volume in &volumes {
		let path = SdPath::cloud(
			CloudServiceType::S3,
			volume.cloud_identifier.clone().unwrap(),
			"",
		);
		let output = DirectoryListingQuery::new(path)
			.execute(harness.core.context.clone(), session.clone())
			.await?;
		assert_eq!(output.total_count, 1);
		assert_eq!(output.files[0].name, "hello");
		file = Some(output.files[0].sd_path.clone());
	}
	assert!(lists.load(Ordering::SeqCst) >= 4);
	assert_eq!(reads.load(Ordering::SeqCst), 0);
	let selected = CloudOpenQuery::from_input(CloudOpenInput {
		path: file.clone().unwrap(),
	})?
	.execute(harness.core.context.clone(), session.clone())
	.await?;
	let CloudOpenOutput::Local { path } = selected else {
		panic!("S3 opens a selected cached file")
	};
	assert_eq!(tokio::fs::read(&path).await?, b"fixture");
	assert!(reads.load(Ordering::SeqCst) >= 1);
	assert_eq!(mutations.load(Ordering::SeqCst), 0);
	let ticket = CloudOpenStartAction::from_input(CloudOpenStartInput {
		path: file.clone().unwrap(),
	})
	.map_err(anyhow::Error::msg)?
	.execute(harness.library.clone(), harness.core.context.clone())
	.await?;
	let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
	loop {
		let status = CloudOpenStatusQuery::from_input(CloudOpenTicket {
			ticket: ticket.ticket,
		})?
		.execute(harness.core.context.clone(), session.clone())
		.await?;
		match status.state {
			CloudOpenState::Ready => {
				assert_eq!(
					tokio::fs::read(status.local_path.unwrap()).await?,
					b"fixture"
				);
				break;
			}
			CloudOpenState::Failed => panic!("Selected-file browser job failed"),
			CloudOpenState::Pending => {
				assert!(std::time::Instant::now() < deadline);
				tokio::time::sleep(std::time::Duration::from_millis(20)).await;
			}
		}
	}
	let other = harness
		.core
		.libraries
		.create_library(
			"Other cloud test library",
			None,
			harness.core.context.clone(),
		)
		.await?;
	let mut foreign = session.clone();
	foreign.current_library_id = Some(other.id());
	assert!(CloudOpenStatusQuery::from_input(CloudOpenTicket {
		ticket: ticket.ticket
	})?
	.execute(harness.core.context.clone(), foreign.clone())
	.await
	.is_err());
	assert!(DirectoryListingQuery::new(file.unwrap())
		.execute(harness.core.context.clone(), foreign)
		.await
		.is_err());
	harness.core.libraries.close_library(other.id()).await?;
	drop(other);
	for volume in &volumes {
		let response = client
			.post(format!("{}/disconnect", setup.url))
			.header("Origin", &origin)
			.form(&[("fingerprint", volume.fingerprint.0.as_str())])
			.send()
			.await?;
		assert_eq!(response.status(), ClientStatusCode::OK);
	}
	let connected: Value = client
		.get(format!("{}/connections", setup.url))
		.send()
		.await?
		.json()
		.await?;
	assert_eq!(connected["connections"].as_array().unwrap().len(), 0);
	assert_eq!(mutations.load(Ordering::SeqCst), 0);
	assert_eq!(
		client
			.post(format!("{}/finish", setup.url))
			.header("Origin", &origin)
			.send()
			.await?
			.status(),
		ClientStatusCode::OK
	);
	fixture.abort();
	harness.shutdown().await?;
	Ok(())
}
