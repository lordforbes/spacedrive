//! Authenticated browser bridge to short-lived daemon cloud setup and selected downloads.
use crate::AppState;
use axum::{
	body::{to_bytes, Body},
	extract::{Path, Request, State},
	http::{header, HeaderMap, StatusCode, Uri},
	response::{IntoResponse, Response},
	Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
	collections::HashMap,
	path::PathBuf,
	sync::Arc,
	time::{Duration, Instant},
};
use tokio::sync::Mutex;
use tower::ServiceExt;
use tower_http::services::ServeFile;
use uuid::Uuid;

type Failure = (StatusCode, &'static str);
#[derive(Clone)]
struct Session {
	url: url::Url,
	created: Instant,
}
struct Download {
	path: PathBuf,
	created: Instant,
}
pub struct Gateway {
	origin: Option<url::Url>,
	sessions: Mutex<HashMap<String, Session>>,
	callbacks: Mutex<HashMap<String, (String, Instant)>>,
	downloads: Mutex<HashMap<String, Download>>,
	client: reqwest::Client,
}
impl Gateway {
	pub fn new(public_url: Option<&str>) -> anyhow::Result<Arc<Self>> {
		let origin = public_url
			.filter(|value| !value.trim().is_empty())
			.map(sd_core::ops::cloud::setup::validate_public_url)
			.transpose()
			.map_err(anyhow::Error::msg)?;
		Ok(Arc::new(Self {
			origin,
			sessions: Mutex::new(HashMap::new()),
			callbacks: Mutex::new(HashMap::new()),
			downloads: Mutex::new(HashMap::new()),
			client: reqwest::Client::builder()
				.redirect(reqwest::redirect::Policy::none())
				.timeout(Duration::from_secs(120))
				.build()?,
		}))
	}
	fn check_origin(&self, headers: &HeaderMap) -> Result<(), Failure> {
		let origin = self.origin.as_ref().ok_or((
			StatusCode::SERVICE_UNAVAILABLE,
			"Cloud access is not configured on this server",
		))?;
		if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
			!= Some(origin.origin().ascii_serialization().as_str())
		{
			return Err((
				StatusCode::FORBIDDEN,
				"This request must come from the configured server address",
			));
		}
		Ok(())
	}
	async fn session(&self, key: &str) -> Result<Session, Failure> {
		let mut sessions = self.sessions.lock().await;
		sessions.retain(|_, s| s.created.elapsed() < Duration::from_secs(15 * 60));
		sessions.get(key).cloned().ok_or((
			StatusCode::GONE,
			"Open cloud connections again; this session expired",
		))
	}
}
fn setup_url(value: &str) -> Result<(String, url::Url), Failure> {
	let url = url::Url::parse(value)
		.map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid daemon setup address"))?;
	let key = url.path().strip_prefix("/s/").unwrap_or("");
	if url.scheme() != "http"
		|| url.host_str() != Some("localhost")
		|| url.port().is_none()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.query().is_some()
		|| url.fragment().is_some()
		|| key.is_empty()
		|| key.len() > 128
		|| !key
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
	{
		return Err((StatusCode::BAD_GATEWAY, "Invalid daemon setup address"));
	}
	Ok((key.to_owned(), url))
}
async fn call(
	state: &AppState,
	action: bool,
	method: &str,
	library: Uuid,
	payload: Value,
) -> Result<Value, Failure> {
	let operation = json!({"method":method,"library_id":library,"payload":payload,"device":null});
	let request = if action {
		json!({"Action":operation})
	} else {
		json!({"Query":operation})
	};
	let Json(response) = crate::daemon_rpc(State(state.clone()), Json(request))
		.await
		.map_err(|_| (StatusCode::BAD_GATEWAY, "The file service is unavailable"))?;
	response.get("JsonOk").cloned().ok_or((
		StatusCode::BAD_REQUEST,
		"The file service could not complete this request",
	))
}
#[derive(Deserialize)]
pub struct StartInput {
	library_id: Uuid,
}
pub async fn start(
	State(state): State<AppState>,
	headers: HeaderMap,
	Json(input): Json<StartInput>,
) -> Result<Json<Value>, Failure> {
	state.cloud.check_origin(&headers)?;
	let result = call(
		&state,
		true,
		"action:cloud.setup.input",
		input.library_id,
		json!({}),
	)
	.await?;
	let (key, url) = setup_url(result["url"].as_str().unwrap_or(""))?;
	let mut sessions = state.cloud.sessions.lock().await;
	sessions.retain(|_, s| s.created.elapsed() < Duration::from_secs(15 * 60));
	if sessions.len() >= 32 {
		return Err((
			StatusCode::TOO_MANY_REQUESTS,
			"Finish another cloud setup first",
		));
	}
	sessions.insert(
		key.clone(),
		Session {
			url,
			created: Instant::now(),
		},
	);
	Ok(Json(json!({"url":format!("/cloud/setup/{key}")})))
}
pub async fn view(
	State(state): State<AppState>,
	Path(key): Path<String>,
	request: Request,
) -> Result<Response, Failure> {
	forward(&state, &key, "", request).await
}
pub async fn proxy(
	State(state): State<AppState>,
	Path((key, tail)): Path<(String, String)>,
	request: Request,
) -> Result<Response, Failure> {
	if !matches!(
		tail.as_str(),
		"connections"
			| "s3" | "oauth/google"
			| "oauth/microsoft"
			| "cancel"
			| "finish"
			| "disconnect"
	) {
		return Err((StatusCode::NOT_FOUND, "Not found"));
	}
	forward(&state, &key, &tail, request).await
}
async fn forward(
	state: &AppState,
	key: &str,
	tail: &str,
	request: Request,
) -> Result<Response, Failure> {
	let session = state.cloud.session(key).await?;
	let method = request.method().clone();
	if method == axum::http::Method::POST {
		state.cloud.check_origin(request.headers())?;
	}
	let mut url = session.url.clone();
	url.set_path(&format!(
		"/s/{key}{}",
		if tail.is_empty() {
			String::new()
		} else {
			format!("/{tail}")
		}
	));
	let mut outgoing = state.cloud.client.request(method.clone(), url);
	if method == axum::http::Method::POST {
		let body = to_bytes(request.into_body(), 16 * 1024)
			.await
			.map_err(|_| (StatusCode::PAYLOAD_TOO_LARGE, "Setup form is too large"))?;
		outgoing = outgoing
			.header(header::ORIGIN, session.url.origin().ascii_serialization())
			.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
			.body(body);
	}
	let response = outgoing
		.send()
		.await
		.map_err(|_| (StatusCode::GONE, "Cloud setup expired; open it again"))?;
	let status = response.status();
	let headers = response.headers().clone();
	let bytes = response
		.bytes()
		.await
		.map_err(|_| (StatusCode::BAD_GATEWAY, "Setup response was interrupted"))?;
	if bytes.len() > 1024 * 1024 {
		return Err((StatusCode::BAD_GATEWAY, "Setup response is too large"));
	}
	if status.is_success() && matches!(tail, "oauth/google" | "oauth/microsoft") {
		let payload: Value = serde_json::from_slice(&bytes)
			.map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid authorization response"))?;
		let authorization = url::Url::parse(payload["url"].as_str().unwrap_or(""))
			.map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid authorization response"))?;
		let parameters: HashMap<_, _> = authorization
			.query_pairs()
			.map(|(k, v)| (k.into_owned(), v.into_owned()))
			.collect();
		let provider = tail.strip_prefix("oauth/").unwrap_or("");
		let expected = format!(
			"{}oauth/{provider}/callback",
			state.cloud.origin.as_ref().ok_or((
				StatusCode::SERVICE_UNAVAILABLE,
				"Cloud sign-in is not configured"
			))?
		);
		if parameters.get("redirect_uri") != Some(&expected) {
			return Err((
				StatusCode::SERVICE_UNAVAILABLE,
				"Restart the daemon with this server's public address before connecting accounts",
			));
		}
		let token = parameters
			.get("state")
			.ok_or((StatusCode::BAD_GATEWAY, "Invalid authorization state"))?;
		let mut callbacks = state.cloud.callbacks.lock().await;
		callbacks.retain(|_, (_, created)| created.elapsed() < Duration::from_secs(10 * 60));
		callbacks.insert(token.clone(), (key.into(), Instant::now()));
	}
	if tail == "finish" && status.is_success() {
		state.cloud.sessions.lock().await.remove(key);
	}
	let mut result = (status, bytes).into_response();
	for name in [
		header::CONTENT_TYPE,
		header::CACHE_CONTROL,
		header::CONTENT_SECURITY_POLICY,
		header::REFERRER_POLICY,
		header::X_CONTENT_TYPE_OPTIONS,
	] {
		if let Some(value) = headers.get(&name) {
			result.headers_mut().insert(name, value.clone());
		}
	}
	Ok(result)
}
pub async fn callback(
	State(state): State<AppState>,
	Path(provider): Path<String>,
	uri: Uri,
) -> Result<Response, Failure> {
	if !matches!(provider.as_str(), "google" | "microsoft") {
		return Err((StatusCode::NOT_FOUND, "Unknown provider"));
	}
	let states: Vec<_> = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
		.filter(|(k, _)| k == "state")
		.map(|(_, v)| v.into_owned())
		.collect();
	if states.len() != 1 {
		return Err((StatusCode::BAD_REQUEST, "Invalid authorization state"));
	}
	let (key, created) = state
		.cloud
		.callbacks
		.lock()
		.await
		.remove(&states[0])
		.ok_or((
			StatusCode::BAD_REQUEST,
			"This sign-in expired; start it again",
		))?;
	if created.elapsed() > Duration::from_secs(10 * 60) {
		return Err((
			StatusCode::BAD_REQUEST,
			"This sign-in expired; start it again",
		));
	}
	let session = state.cloud.session(&key).await?;
	let mut url = session.url;
	url.set_path(&format!("/oauth/{provider}/callback"));
	url.set_query(uri.query());
	let response = state.cloud.client.get(url).send().await.map_err(|_| {
		(
			StatusCode::BAD_GATEWAY,
			"Sign-in could not finish; reconnect the account",
		)
	})?;
	let status = response.status();
	let headers = response.headers().clone();
	let body = response
		.bytes()
		.await
		.map_err(|_| (StatusCode::BAD_GATEWAY, "Sign-in response was interrupted"))?;
	let mut response = (status, body).into_response();
	for name in [
		header::CONTENT_TYPE,
		header::CACHE_CONTROL,
		header::CONTENT_SECURITY_POLICY,
		header::REFERRER_POLICY,
		header::X_CONTENT_TYPE_OPTIONS,
	] {
		if let Some(value) = headers.get(&name) {
			response.headers_mut().insert(name, value.clone());
		}
	}
	Ok(response)
}
#[derive(Deserialize)]
pub struct OpenInput {
	library_id: Uuid,
	path: sd_core::domain::SdPath,
}
pub async fn open(
	State(state): State<AppState>,
	headers: HeaderMap,
	Json(input): Json<OpenInput>,
) -> Result<Json<Value>, Failure> {
	state.cloud.check_origin(&headers)?;
	let value = call(
		&state,
		true,
		"action:cloud.open_start.input",
		input.library_id,
		json!({"path":input.path}),
	)
	.await?;
	Ok(Json(value))
}
#[derive(Deserialize)]
pub struct StatusInput {
	library_id: Uuid,
}
pub async fn open_status(
	State(state): State<AppState>,
	Path(ticket): Path<Uuid>,
	axum::extract::Query(input): axum::extract::Query<StatusInput>,
) -> Result<Json<Value>, Failure> {
	let mut value = call(
		&state,
		false,
		"query:cloud.open_status",
		input.library_id,
		json!({"ticket":ticket}),
	)
	.await?;
	if value["state"] != "ready" {
		return Ok(Json(value));
	}
	if let Some(url) = value["url"].as_str() {
		let parsed = url::Url::parse(url)
			.map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid document viewer"))?;
		if parsed.scheme() != "https"
			|| !matches!(
				parsed.host_str(),
				Some("docs.google.com" | "drive.google.com")
			) {
			return Err((StatusCode::BAD_GATEWAY, "Unexpected document viewer"));
		}
		return Ok(Json(value));
	}
	let path = PathBuf::from(
		value["local_path"]
			.as_str()
			.ok_or((StatusCode::BAD_GATEWAY, "File was not downloaded"))?,
	);
	let path = cache_file(&state.data_dir, path).await?;
	let token = Uuid::new_v4().to_string();
	let mut downloads = state.cloud.downloads.lock().await;
	downloads.retain(|_, d| d.created.elapsed() < Duration::from_secs(15 * 60));
	if downloads.len() >= 128 {
		return Err((
			StatusCode::TOO_MANY_REQUESTS,
			"Too many active file downloads",
		));
	}
	downloads.insert(
		token.clone(),
		Download {
			path,
			created: Instant::now(),
		},
	);
	value["local_path"] = Value::Null;
	value["url"] = format!("/cloud/download/{token}").into();
	Ok(Json(value))
}

async fn cache_file(data: &std::path::Path, path: PathBuf) -> Result<PathBuf, Failure> {
	let cache = tokio::fs::canonicalize(data.join("cloud-open-cache"))
		.await
		.map_err(|_| (StatusCode::GONE, "Cached file is unavailable"))?;
	let file = tokio::fs::canonicalize(path)
		.await
		.map_err(|_| (StatusCode::GONE, "Cached file is unavailable"))?;
	if file.parent() != Some(cache.as_path())
		|| !tokio::fs::metadata(&file)
			.await
			.map_err(|_| (StatusCode::GONE, "Cached file is unavailable"))?
			.is_file()
	{
		return Err((StatusCode::FORBIDDEN, "File is outside the cloud cache"));
	}
	Ok(file)
}
pub async fn download(
	State(state): State<AppState>,
	Path(token): Path<String>,
	request: Request,
) -> Result<Response, Failure> {
	let path = {
		let downloads = state.cloud.downloads.lock().await;
		let download = downloads
			.get(&token)
			.filter(|d| d.created.elapsed() < Duration::from_secs(15 * 60))
			.ok_or((
				StatusCode::GONE,
				"Open the file again; this download link expired",
			))?;
		download.path.clone()
	};
	let path = cache_file(&state.data_dir, path).await?;
	let full_name = path.file_name().unwrap_or_default().to_string_lossy();
	let name = if full_name
		.get(..36)
		.is_some_and(|prefix| Uuid::parse_str(prefix).is_ok())
		&& full_name.get(36..37) == Some("-")
	{
		full_name.get(37..).unwrap_or(&full_name)
	} else {
		&full_name
	};
	let filename = url::form_urlencoded::byte_serialize(name.as_bytes())
		.collect::<String>()
		.replace('+', "%20");
	let mut response = ServeFile::new(path)
		.oneshot(request)
		.await
		.map_err(|_| {
			(
				StatusCode::INTERNAL_SERVER_ERROR,
				"Could not serve the selected file",
			)
		})?
		.map(Body::new);
	response
		.headers_mut()
		.insert(header::CACHE_CONTROL, "private, no-store".parse().unwrap());
	response
		.headers_mut()
		.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
	response.headers_mut().insert(
		header::CONTENT_DISPOSITION,
		format!("attachment; filename=\"download\"; filename*=UTF-8''{filename}")
			.parse()
			.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Invalid download name"))?,
	);
	Ok(response)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn setup_addresses_are_only_issued_loopback_capabilities() {
		assert!(setup_url("http://localhost:1234/s/issued_key-1").is_ok());
		for address in [
			"http://evil.example:1234/s/key",
			"https://localhost:1234/s/key",
			"http://localhost:1234/s/../key",
			"http://user@localhost:1234/s/key",
			"http://localhost:1234/s/key?target=elsewhere",
		] {
			assert!(setup_url(address).is_err());
		}
	}
	#[test]
	fn setup_posts_require_the_configured_origin() {
		let gateway = Gateway::new(Some("https://files.example")).unwrap();
		let mut headers = HeaderMap::new();
		assert!(gateway.check_origin(&headers).is_err());
		headers.insert(header::ORIGIN, "https://attacker.example".parse().unwrap());
		assert!(gateway.check_origin(&headers).is_err());
		headers.insert(header::ORIGIN, "https://files.example".parse().unwrap());
		assert!(gateway.check_origin(&headers).is_ok());
	}
	#[tokio::test]
	async fn downloads_cannot_escape_cache_through_paths_or_symlinks() {
		let data = tempfile::tempdir().unwrap();
		let cache = data.path().join("cloud-open-cache");
		tokio::fs::create_dir(&cache).await.unwrap();
		let allowed = cache.join("chosen.txt");
		tokio::fs::write(&allowed, "fixture").await.unwrap();
		assert!(cache_file(data.path(), allowed).await.is_ok());
		let outside = data.path().join("private.txt");
		tokio::fs::write(&outside, "private").await.unwrap();
		assert!(cache_file(data.path(), outside.clone()).await.is_err());
		#[cfg(unix)]
		{
			let link = cache.join("link");
			std::os::unix::fs::symlink(outside, &link).unwrap();
			assert!(cache_file(data.path(), link).await.is_err());
		}
	}
}

#[cfg(test)]
mod proxy_tests {
	use super::*;
	use axum::{routing::post, Form, Router};
	use std::sync::atomic::{AtomicUsize, Ordering};
	#[tokio::test]
	async fn authenticated_bridge_checks_browser_origin_and_never_forwards_login_headers() {
		let hits = Arc::new(AtomicUsize::new(0));
		let counted = hits.clone();
		let router = Router::new().route(
			"/s/fixture_key/s3",
			post(
				move |headers: HeaderMap, Form(form): Form<HashMap<String, String>>| {
					let hits = counted.clone();
					async move {
						assert!(headers.get(header::AUTHORIZATION).is_none());
						let host = headers.get(header::HOST).unwrap().to_str().unwrap();
						assert_eq!(
							headers.get(header::ORIGIN).unwrap().to_str().unwrap(),
							format!("http://{host}")
						);
						assert_eq!(form.get("name").map(String::as_str), Some("fixture"));
						hits.fetch_add(1, Ordering::SeqCst);
						Json(json!({"connected":true}))
					}
				},
			),
		);
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let port = listener.local_addr().unwrap().port();
		let fixture = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
		let gateway = Gateway::new(Some("https://files.example")).unwrap();
		gateway.sessions.lock().await.insert(
			"fixture_key".into(),
			Session {
				url: format!("http://localhost:{port}/s/fixture_key")
					.parse()
					.unwrap(),
				created: Instant::now(),
			},
		);
		let state = AppState {
			cloud: gateway,
			socket_addr: "unused".into(),
			data_dir: PathBuf::new(),
		};
		let bad = Request::builder()
			.method("POST")
			.header(header::ORIGIN, "https://attacker.example")
			.body(Body::from("name=fixture"))
			.unwrap();
		assert_eq!(
			forward(&state, "fixture_key", "s3", bad)
				.await
				.unwrap_err()
				.0,
			StatusCode::FORBIDDEN
		);
		assert_eq!(hits.load(Ordering::SeqCst), 0);
		let good = Request::builder()
			.method("POST")
			.header(header::ORIGIN, "https://files.example")
			.header(header::AUTHORIZATION, "Basic fixture-only")
			.body(Body::from("name=fixture"))
			.unwrap();
		assert_eq!(
			forward(&state, "fixture_key", "s3", good)
				.await
				.unwrap()
				.status(),
			StatusCode::OK
		);
		assert_eq!(hits.load(Ordering::SeqCst), 1);
		fixture.abort();
	}
}
