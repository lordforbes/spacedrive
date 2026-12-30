//! Short-lived loopback setup. Account credentials never cross the daemon RPC API.

use super::{connect, direct_config, disconnect};
use crate::{
	context::CoreContext,
	crypto::cloud_credentials::CloudCredential,
	infra::action::{error::ActionError, LibraryAction},
	library::Library,
	volume::{
		backend::{
			direct::{exchange_code, GOOGLE_SCOPE},
			CloudServiceType,
		},
		VolumeFingerprint,
	},
};
use axum::{
	extract::{DefaultBodyLimit, Form, Path as AxumPath, Query, State},
	http::{header, HeaderMap, StatusCode},
	response::{Html, IntoResponse, Response},
	routing::{get, post},
	Json, Router,
};
use oauth2::{CsrfToken, PkceCodeChallenge, PkceCodeVerifier};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use std::{
	sync::{Arc, OnceLock},
	time::{Duration, Instant},
};
use tokio::sync::{oneshot, Mutex, Semaphore};

static SETUPS: OnceLock<Arc<Semaphore>> = OnceLock::new();
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudSetupInput {}
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CloudSetupOutput {
	pub url: String,
}
pub struct CloudSetupAction;
impl LibraryAction for CloudSetupAction {
	type Input = CloudSetupInput;
	type Output = CloudSetupOutput;
	fn from_input(_: Self::Input) -> Result<Self, String> {
		Ok(Self)
	}
	async fn execute(
		self,
		library: Arc<Library>,
		context: Arc<CoreContext>,
	) -> Result<Self::Output, ActionError> {
		let public_url = std::env::var("SD_PUBLIC_URL")
			.ok()
			.filter(|value| !value.trim().is_empty())
			.map(|url| validate_public_url(&url))
			.transpose()
			.map_err(|_| ActionError::InvalidInput("Invalid server public URL".into()))?;
		let permit = SETUPS
			.get_or_init(|| Arc::new(Semaphore::new(4)))
			.clone()
			.try_acquire_owned()
			.map_err(|_| {
				ActionError::InvalidInput(
					"Close or finish the other cloud setup windows first".into(),
				)
			})?;
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
			.await
			.map_err(|_| ActionError::Internal("Could not start local cloud setup".into()))?;
		let port = listener
			.local_addr()
			.map_err(|_| ActionError::Internal("Could not read setup address".into()))?
			.port();
		let (finish_sender, finish_receiver) = oneshot::channel();
		let state = Arc::new(Setup {
			context,
			library,
			port,
			public_url,
			key: CsrfToken::new_random().secret().clone(),
			pending: Mutex::new(None),
			finish: Mutex::new(Some(finish_sender)),
		});
		let url = state.loopback_home();
		let router = Router::new()
			.route("/s/:key", get(index))
			.route("/s/:key/connections", get(connections))
			.route("/s/:key/s3", post(s3))
			.route("/s/:key/oauth/:provider", post(oauth_start))
			.route("/s/:key/cancel", post(cancel))
			.route("/s/:key/finish", post(finish))
			.route("/s/:key/disconnect", post(remove))
			.route("/oauth/:provider/callback", get(callback))
			.layer(DefaultBodyLimit::max(16 * 1024))
			.layer(axum::middleware::from_fn(security_headers))
			.with_state(state);
		tokio::spawn(async move {
			let _permit = permit;
			let _ = axum::serve(listener, router)
				.with_graceful_shutdown(async {
					tokio::select!{_ = tokio::time::sleep(Duration::from_secs(15*60))=>{}, _ = finish_receiver=>{}}
				})
				.await;
		});
		Ok(CloudSetupOutput { url })
	}
	fn action_kind(&self) -> &'static str {
		"cloud.setup"
	}
}
crate::register_library_action!(CloudSetupAction, "cloud.setup");

struct Setup {
	context: Arc<CoreContext>,
	library: Arc<Library>,
	port: u16,
	public_url: Option<url::Url>,
	key: String,
	pending: Mutex<Option<Attempt>>,
	finish: Mutex<Option<oneshot::Sender<()>>>,
}
struct Attempt {
	provider: CloudServiceType,
	state: String,
	verifier: PkceCodeVerifier,
	client: ClientConfig,
	redirect: String,
	name: String,
	created: Instant,
}
#[derive(Deserialize)]
struct ClientConfig {
	client_id: String,
	#[serde(default)]
	client_secret: String,
}
impl Setup {
	fn home(&self) -> String {
		if let Some(base) = &self.public_url {
			return format!("{}cloud/setup/{}", base, self.key);
		}
		self.loopback_home()
	}
	fn loopback_home(&self) -> String {
		format!("http://localhost:{}/s/{}", self.port, self.key)
	}
	fn valid(&self, key: &str, headers: &HeaderMap, post: bool) -> bool {
		key == self.key && valid_headers(headers, self.port, post)
	}
	async fn client(&self, provider: CloudServiceType) -> Result<ClientConfig, String> {
		let filename = if provider == CloudServiceType::GoogleDrive {
			"google.json"
		} else {
			"microsoft.json"
		};
		let mut roots = vec![self.context.data_dir.join("cloud-client-config")];
		if let Some(base) = self
			.context
			.data_dir
			.parent()
			.and_then(|path| path.parent())
		{
			roots.push(base.join("cloud-client-config"));
		}
		if let Some(base) = dirs::data_dir() {
			roots.push(base.join("Spacedrive DA Preview/cloud-client-config"));
		}
		for root in roots {
			let Ok(bytes) = tokio::fs::read(root.join(filename)).await else {
				continue;
			};
			let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
				"The administrator's OAuth client configuration is invalid".to_string()
			})?;
			let value = if self.public_url.is_some() {
				value.get("web").ok_or_else(|| {
					"This server needs a web OAuth client configuration".to_string()
				})?
			} else {
				value.get("installed").unwrap_or(&value)
			}
			.clone();
			let config: ClientConfig = serde_json::from_value(value).map_err(|_| {
				"The administrator's OAuth client configuration is incomplete".to_string()
			})?;
			if config.client_id.is_empty()
				|| ((provider == CloudServiceType::GoogleDrive || self.public_url.is_some())
					&& config.client_secret.is_empty())
			{
				return Err("The administrator's OAuth client configuration is incomplete".into());
			}
			return Ok(config);
		}
		Err("This provider needs its administrator OAuth configuration installed first".into())
	}
}

/// A server's callback origin is administrator configuration, never request headers.
pub fn validate_public_url(value: &str) -> Result<url::Url, &'static str> {
	let url = url::Url::parse(value).map_err(|_| "Invalid public URL")?;
	let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
	if (url.scheme() != "https" && !(loopback && url.scheme() == "http"))
		|| url.host_str().is_none()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.path() != "/"
		|| url.query().is_some()
		|| url.fragment().is_some()
	{
		return Err("Use an HTTPS origin, or HTTP loopback for local testing");
	}
	Ok(url)
}
fn valid_headers(headers: &HeaderMap, port: u16, post: bool) -> bool {
	let host = headers
		.get(header::HOST)
		.and_then(|value| value.to_str().ok());
	if host != Some(format!("localhost:{port}").as_str())
		&& host != Some(format!("127.0.0.1:{port}").as_str())
	{
		return false;
	}
	if post
		&& headers
			.get(header::ORIGIN)
			.and_then(|value| value.to_str().ok())
			!= Some(format!("http://localhost:{port}").as_str())
	{
		return false;
	}
	true
}
async fn security_headers(
	request: axum::extract::Request,
	next: axum::middleware::Next,
) -> Response {
	let mut response = next.run(request).await;
	let headers = response.headers_mut();
	headers.insert(
		header::CACHE_CONTROL,
		axum::http::HeaderValue::from_static("no-store"),
	);
	headers.insert(
		"referrer-policy",
		axum::http::HeaderValue::from_static("no-referrer"),
	);
	headers.insert(
		"x-content-type-options",
		axum::http::HeaderValue::from_static("nosniff"),
	);
	headers.insert("content-security-policy",axum::http::HeaderValue::from_static("default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"));
	response
}
fn error(status: StatusCode, message: &str) -> Response {
	(status, Json(json!({"error":message}))).into_response()
}
fn unauthorized() -> Response {
	error(
		StatusCode::FORBIDDEN,
		"This setup session is invalid or expired. Open Cloud connections again in Spacedrive.",
	)
}
async fn index(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
) -> Response {
	if !state.valid(&key, &headers, false) {
		return unauthorized();
	}
	Html(include_str!("setup.html")).into_response()
}
async fn connections(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
) -> Response {
	if !state.valid(&key, &headers, false) {
		return unauthorized();
	}
	let volumes = state.context.volume_manager.get_all_volumes().await;
	let connected:Vec<_>=volumes.iter().filter(|volume|volume.library_id==Some(state.library.id())&&direct_config(volume.cloud_config.as_ref())).map(|volume|json!({"fingerprint":volume.fingerprint.0,"name":volume.name,"service":volume.parse_cloud_identity().map(|(service,_)|service.scheme())})).collect();
	Json(json!({"server_mode":state.public_url.is_some(),"connections":connected,"google_available":state.client(CloudServiceType::GoogleDrive).await.is_ok(),"microsoft_available":state.client(CloudServiceType::OneDrive).await.is_ok()})).into_response()
}
#[derive(Deserialize)]
struct S3Input {
	name: String,
	bucket: String,
	region: String,
	#[serde(default)]
	endpoint: String,
	access_key_id: String,
	secret_access_key: String,
}
fn validate_s3(input: &S3Input) -> Result<(), &'static str> {
	if input.name.trim().is_empty()
		|| input.bucket.trim().is_empty()
		|| input.bucket.contains(['/', '\\', '\0'])
		|| input.access_key_id.trim().is_empty()
		|| input.secret_access_key.is_empty()
	{
		return Err("Name, bucket and both S3 credentials are required");
	}
	if !input.endpoint.trim().is_empty() {
		let url =
			url::Url::parse(input.endpoint.trim()).map_err(|_| "Enter a valid S3 endpoint URL")?;
		let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
		if (url.scheme() != "https" && !(url.scheme() == "http" && local))
			|| !url.username().is_empty()
			|| url.password().is_some()
			|| url.query().is_some()
			|| url.fragment().is_some()
		{
			return Err("Use an HTTPS S3 endpoint without embedded credentials, query or fragment");
		}
	}
	Ok(())
}
async fn s3(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
	Form(input): Form<S3Input>,
) -> Response {
	if !state.valid(&key, &headers, true) {
		return unauthorized();
	}
	if let Err(message) = validate_s3(&input) {
		return error(StatusCode::BAD_REQUEST, message);
	}
	let region = if input.region.trim().is_empty() {
		"us-east-1"
	} else {
		input.region.trim()
	};
	let endpoint = (!input.endpoint.trim().is_empty()).then(|| input.endpoint.trim().to_owned());
	let config = json!({"bucket":input.bucket.trim(),"region":region,"endpoint":endpoint});
	let credential = CloudCredential::new_access_key(
		CloudServiceType::S3,
		input.access_key_id.trim().into(),
		input.secret_access_key,
		None,
	);
	match connect(&state.context,&state.library,input.name,credential,config).await{
		Ok(_)=>Json(json!({"connected":true})).into_response(),
		Err(_)=>error(StatusCode::BAD_REQUEST,"Could not connect to this bucket. Check the endpoint, region and read-only object/list permissions."),
	}
}
#[derive(Deserialize)]
struct AccountName {
	#[serde(default)]
	name: String,
}
fn service(provider: &str) -> Option<CloudServiceType> {
	match provider {
		"google" => Some(CloudServiceType::GoogleDrive),
		"microsoft" => Some(CloudServiceType::OneDrive),
		_ => None,
	}
}
async fn oauth_start(
	State(state): State<Arc<Setup>>,
	AxumPath((key, provider)): AxumPath<(String, String)>,
	headers: HeaderMap,
	Form(input): Form<AccountName>,
) -> Response {
	if !state.valid(&key, &headers, true) {
		return unauthorized();
	}
	let Some(provider) = service(&provider) else {
		return error(StatusCode::BAD_REQUEST, "Unknown provider");
	};
	let client = match state.client(provider).await {
		Ok(client) => client,
		Err(message) => return error(StatusCode::BAD_REQUEST, &message),
	};
	let mut pending = state.pending.lock().await;
	if pending
		.as_ref()
		.is_some_and(|attempt| attempt.created.elapsed() < Duration::from_secs(10 * 60))
	{
		return error(
			StatusCode::CONFLICT,
			"Finish the current sign-in or cancel it before starting another",
		);
	}
	let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
	let csrf = CsrfToken::new_random();
	let redirect = if let Some(base) = &state.public_url {
		format!(
			"{}oauth/{}/callback",
			base,
			if provider == CloudServiceType::GoogleDrive {
				"google"
			} else {
				"microsoft"
			}
		)
	} else if provider == CloudServiceType::GoogleDrive {
		format!("http://127.0.0.1:{}/oauth/google/callback", state.port)
	} else {
		format!("http://localhost:{}/oauth/microsoft/callback", state.port)
	};
	let mut auth = url::Url::parse(if provider == CloudServiceType::GoogleDrive {
		"https://accounts.google.com/o/oauth2/v2/auth"
	} else {
		"https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
	})
	.expect("fixed provider authorization URL");
	auth.query_pairs_mut()
		.append_pair("client_id", &client.client_id)
		.append_pair("redirect_uri", &redirect)
		.append_pair("response_type", "code")
		.append_pair("state", csrf.secret())
		.append_pair("code_challenge", challenge.as_str())
		.append_pair("code_challenge_method", "S256");
	if provider == CloudServiceType::GoogleDrive {
		auth.query_pairs_mut()
			.append_pair("scope", GOOGLE_SCOPE)
			.append_pair("access_type", "offline")
			.append_pair("prompt", "consent select_account")
			.append_pair("include_granted_scopes", "false");
	} else {
		auth.query_pairs_mut()
			.append_pair("scope", "Files.Read offline_access")
			.append_pair("prompt", "select_account");
	}
	let name = if input.name.trim().is_empty() {
		if provider == CloudServiceType::GoogleDrive {
			"Google Drive"
		} else {
			"OneDrive"
		}
		.to_owned()
	} else {
		input.name.trim().chars().take(128).collect()
	};
	*pending = Some(Attempt {
		provider,
		state: csrf.secret().clone(),
		verifier,
		client,
		redirect,
		name,
		created: Instant::now(),
	});
	Json(json!({"url":auth.as_str()})).into_response()
}
#[derive(Deserialize)]
struct Callback {
	state: Option<String>,
	code: Option<String>,
	error: Option<String>,
}
fn callback_page(state: &Setup, message: &str) -> Response {
	Html(format!("<!doctype html><meta charset=utf-8><title>Spacedrive cloud connection</title><style>body{{font:16px system-ui;background:#111318;color:#eee;max-width:40rem;margin:4rem auto;padding:1rem}}a{{color:#b8caff}}</style><h1>Spacedrive DA Preview</h1><p>{message}</p><p><a href=\"{}\">Return to cloud connections</a></p>",state.home())).into_response()
}
async fn callback(
	State(state): State<Arc<Setup>>,
	AxumPath(provider): AxumPath<String>,
	headers: HeaderMap,
	Query(input): Query<Callback>,
) -> Response {
	if !valid_headers(&headers, state.port, false) {
		return unauthorized();
	}
	let mut pending = state.pending.lock().await;
	let Some(attempt) = pending.as_ref() else {
		return callback_page(&state,"This sign-in has expired or was already completed. Start again from cloud connections.");
	};
	if service(&provider) != Some(attempt.provider)
		|| input.state.as_deref() != Some(attempt.state.as_str())
		|| attempt.created.elapsed() > Duration::from_secs(10 * 60)
	{
		return error(
			StatusCode::BAD_REQUEST,
			"The sign-in response does not match this session",
		);
	}
	let Some(attempt) = pending.take() else {
		return unauthorized();
	};
	drop(pending);
	if input.error.is_some() {
		return callback_page(
			&state,
			"Sign-in was cancelled or declined. Nothing was connected.",
		);
	}
	let Some(code) = input.code else {
		return callback_page(
			&state,
			"The provider did not supply an authorization code. Start sign-in again.",
		);
	};
	let token=match exchange_code(attempt.provider,&attempt.client.client_id,&attempt.client.client_secret,&code,attempt.verifier.secret(),&attempt.redirect).await{Ok(token)=>token,Err(_)=>return callback_page(&state,"The provider declined the token exchange. Check the desktop OAuth registration and start again.")};
	let Some(refresh) = token.refresh_token.filter(|token| !token.is_empty()) else {
		return callback_page(&state,"The provider did not allow ongoing access. Reconnect and allow offline access, or ask the account administrator.");
	};
	let credential = CloudCredential::new_oauth(
		attempt.provider,
		token.access_token,
		refresh,
		attempt.client.client_id,
		attempt.client.client_secret,
		Some(
			chrono::Utc::now()
				+ chrono::Duration::seconds(token.expires_in.unwrap_or(3600).min(86400) as i64),
		),
	);
	match connect(&state.context,&state.library,attempt.name,credential,json!({})).await{
		Ok(_)=>callback_page(&state,"Connected. Your folders are now available in Spacedrive. Browsing does not synchronize or download your files."),
		Err(_)=>callback_page(&state,"Sign-in succeeded, but drive access could not be verified. Check that the Drive API is enabled and that the account has a drive and the requested read permission."),
	}
}
async fn cancel(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
) -> Response {
	if !state.valid(&key, &headers, true) {
		return unauthorized();
	}
	*state.pending.lock().await = None;
	Json(json!({"cancelled":true})).into_response()
}
async fn finish(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
) -> Response {
	if !state.valid(&key, &headers, true) {
		return unauthorized();
	}
	*state.pending.lock().await = None;
	if let Some(finish) = state.finish.lock().await.take() {
		let _ = finish.send(());
	}
	Json(json!({"closed":true})).into_response()
}

#[derive(Deserialize)]
struct Remove {
	fingerprint: String,
}
async fn remove(
	State(state): State<Arc<Setup>>,
	AxumPath(key): AxumPath<String>,
	headers: HeaderMap,
	Form(input): Form<Remove>,
) -> Response {
	if !state.valid(&key, &headers, true) {
		return unauthorized();
	}
	match disconnect(
		&state.context,
		&state.library,
		&VolumeFingerprint(input.fingerprint),
	)
	.await
	{
		Ok(()) => Json(json!({"removed":true})).into_response(),
		Err(_) => error(
			StatusCode::BAD_REQUEST,
			"Connection could not be removed; reopen cloud setup and retry",
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn cloud_server_callbacks_require_a_trusted_origin() {
		assert!(validate_public_url("https://files.example").is_ok());
		assert!(validate_public_url("http://localhost:8080").is_ok());
		for origin in [
			"http://files.example",
			"http://10.0.0.1",
			"https://user:secret@files.example",
			"https://files.example/path",
			"https://files.example/?redirect=elsewhere",
			"https://files.example/#fragment",
		] {
			assert!(validate_public_url(origin).is_err());
		}
	}

	#[test]
	fn cloud_setup_rejects_foreign_hosts_and_cross_origin_posts() {
		let mut headers = HeaderMap::new();
		headers.insert(header::HOST, "localhost:1234".parse().unwrap());
		assert!(valid_headers(&headers, 1234, false));
		assert!(!valid_headers(&headers, 1234, true));
		headers.insert(header::ORIGIN, "https://elsewhere.example".parse().unwrap());
		assert!(!valid_headers(&headers, 1234, true));
		headers.insert(header::ORIGIN, "http://localhost:1234".parse().unwrap());
		assert!(valid_headers(&headers, 1234, true));
		headers.insert(header::HOST, "elsewhere.example".parse().unwrap());
		assert!(!valid_headers(&headers, 1234, false));
	}
	#[test]
	fn s3_endpoints_do_not_embed_or_send_credentials_over_public_http() {
		let input = |endpoint: &str| S3Input {
			name: "R2".into(),
			bucket: "test".into(),
			region: "auto".into(),
			endpoint: endpoint.into(),
			access_key_id: "fixture".into(),
			secret_access_key: "fixture".into(),
		};
		for endpoint in [
			"http://objects.example",
			"https://key:secret@objects.example",
			"https://objects.example?secret=x",
		] {
			assert!(validate_s3(&input(endpoint)).is_err());
		}
		assert!(validate_s3(&input("https://account.r2.cloudflarestorage.com")).is_ok());
		assert!(validate_s3(&input("http://127.0.0.1:9000")).is_ok());
	}
}
