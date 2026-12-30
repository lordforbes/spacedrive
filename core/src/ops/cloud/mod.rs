//! Direct cloud browsing and browser-based account setup.

pub mod browser_open;
pub mod open;
pub mod setup;

use crate::{
	context::CoreContext,
	crypto::{
		cloud_credentials::{CloudCredential, CloudCredentialManager},
		key_manager::KeyManager,
	},
	domain::volume::{DiskType, MountType, Volume, VolumeType},
	infra::event::Event,
	library::Library,
	volume::{backend::direct::DirectBackend, VolumeBackend, VolumeFingerprint},
};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

pub(crate) fn direct_config(config: Option<&Value>) -> bool {
	config.is_some_and(|config| config["direct_version"] == 1)
}

pub(crate) async fn restore(
	library: &Arc<Library>,
	key_manager: Arc<KeyManager>,
	fingerprint: VolumeFingerprint,
	device_id: Uuid,
	id: Uuid,
	name: String,
	identifier: String,
	credential: CloudCredential,
	config: Value,
) -> anyhow::Result<(Volume, Arc<DirectBackend>)> {
	let service = credential.service;
	let manager = Arc::new(CloudCredentialManager::new(
		key_manager,
		library.db().clone(),
		library.id(),
	));
	let backend = Arc::new(
		DirectBackend::new(
			manager,
			library.id(),
			fingerprint.0.clone(),
			credential,
			&config,
		)
		.await?,
	);
	let mount = PathBuf::from(format!("{}://{}", service.scheme(), identifier));
	let mut volume = Volume::new(device_id, fingerprint, name, mount.clone());
	volume.id = id;
	volume.library_id = Some(library.id());
	volume.is_tracked = true;
	volume.is_read_only = true;
	volume.volume_type = VolumeType::Cloud;
	volume.mount_type = MountType::Network;
	volume.disk_type = DiskType::Network;
	volume.mount_points = vec![mount];
	volume.cloud_identifier = Some(identifier);
	volume.cloud_config = Some(config);
	volume.backend = Some(backend.clone());
	volume.auto_track_eligible = false;
	Ok((volume, backend))
}

pub(crate) async fn connect(
	context: &Arc<CoreContext>,
	library: &Arc<Library>,
	name: String,
	credential: CloudCredential,
	mut config: Value,
) -> anyhow::Result<Volume> {
	let name = name.trim();
	anyhow::ensure!(
		!name.is_empty() && name.chars().count() <= 128,
		"Choose a connection name of up to 128 characters"
	);
	config["direct_version"] = 1.into();
	let identifier = Uuid::new_v4();
	let fingerprint = VolumeFingerprint::from_network_volume(
		"direct-cloud-v1",
		&format!("{}/{identifier}", library.id()),
	);
	let manager = CloudCredentialManager::new(
		context.key_manager.clone(),
		library.db().clone(),
		library.id(),
	);
	let (volume, backend) = restore(
		library,
		context.key_manager.clone(),
		fingerprint.clone(),
		crate::device::get_current_device_id(),
		Uuid::new_v5(&Uuid::NAMESPACE_OID, fingerprint.0.as_bytes()),
		name.into(),
		identifier.to_string(),
		credential,
		config,
	)
	.await?;
	// The validation can refresh a short-lived token. Persist the backend's
	// latest credential, not the original token response it was built from.
	let checked = tokio::time::timeout(
		std::time::Duration::from_secs(45),
		backend.read_dir(std::path::Path::new("/")),
	)
	.await;
	if !matches!(checked, Ok(Ok(_))) {
		let _ = manager.delete_credential(library.id(), &fingerprint.0);
		anyhow::bail!("Cloud metadata access could not be verified");
	}
	if backend.persist_current_credentials().await.is_err() {
		let _ = manager.delete_credential(library.id(), &fingerprint.0);
		anyhow::bail!("Could not save account credentials");
	}
	context
		.volume_manager
		.register_cloud_volume(volume.clone())
		.await;
	if context
		.volume_manager
		.track_volume(library, &fingerprint, Some(name.into()))
		.await
		.is_err()
	{
		context
			.volume_manager
			.forget_direct_connection(library.id(), &fingerprint)
			.await;
		let _ = manager.delete_credential(library.id(), &fingerprint.0);
		anyhow::bail!("Could not save cloud connection");
	}
	context.events.emit(Event::Refresh);
	Ok(volume)
}

pub(crate) async fn disconnect(
	context: &Arc<CoreContext>,
	library: &Arc<Library>,
	fingerprint: &VolumeFingerprint,
) -> anyhow::Result<()> {
	let volume = context
		.volume_manager
		.get_volume(fingerprint)
		.await
		.ok_or_else(|| anyhow::anyhow!("Connection not found"))?;
	anyhow::ensure!(
		volume.library_id == Some(library.id()) && direct_config(volume.cloud_config.as_ref()),
		"Connection does not belong to this library"
	);
	context
		.volume_manager
		.untrack_volume(library, fingerprint)
		.await?;
	let manager = CloudCredentialManager::new(
		context.key_manager.clone(),
		library.db().clone(),
		library.id(),
	);
	let deleted = manager.delete_credential(library.id(), &fingerprint.0);
	context
		.volume_manager
		.forget_direct_connection(library.id(), fingerprint)
		.await;
	context.events.emit(Event::Refresh);
	deleted?;
	Ok(())
}
