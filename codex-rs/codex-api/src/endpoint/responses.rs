use crate::auth::SharedAuthProvider;
use crate::common::ResponseStream;
use crate::common::ResponsesApiRequest;
use crate::common::with_tool_results;
use crate::endpoint::session::EndpointSession;
use crate::error::ApiError;
use crate::provider::Provider;
use crate::request_observer::HttpRequestObservation;
use crate::request_observer::ResponsesEndpoint;
use crate::request_observer::ResponsesRequestObserver;
use crate::request_observer::SafeTransportIdentity;
use crate::requests::Compression;
use crate::requests::headers::build_session_headers;
use crate::requests::headers::insert_header;
use crate::requests::headers::subagent_header;
use crate::sse::spawn_response_stream;
use crate::telemetry::SseTelemetry;
use codex_client::EncodedJsonBody;
use codex_client::HttpTransport;
use codex_client::RequestBody;
use codex_client::RequestCompression;
use codex_client::RequestTelemetry;
use codex_client::TransportError;
use codex_protocol::models::ToolResultBody;
use codex_protocol::protocol::SessionSource;
use http::HeaderMap;
use http::HeaderValue;
use http::Method;
use http::StatusCode;
use serde_json::Value;
use std::sync::Arc;
use std::sync::OnceLock;
use tracing::instrument;

pub struct ResponsesClient<T: HttpTransport> {
    session: EndpointSession<T>,
    sse_telemetry: Option<Arc<dyn SseTelemetry>>,
    request_observer: Option<Arc<dyn ResponsesRequestObserver>>,
    endpoint: ResponsesEndpoint,
}

#[derive(Default)]
pub struct ResponsesOptions {
    pub session_id: Option<String>,
    pub thread_id: Option<String>,
    pub session_source: Option<SessionSource>,
    pub extra_headers: HeaderMap,
    pub compression: Compression,
    pub tool_results: Vec<(usize, usize, Arc<ToolResultBody>)>,
    pub turn_state: Option<Arc<OnceLock<String>>>,
}

impl<T: HttpTransport> ResponsesClient<T> {
    pub fn new(transport: T, provider: Provider, auth: SharedAuthProvider) -> Self {
        Self {
            session: EndpointSession::new(transport, provider, auth),
            sse_telemetry: None,
            request_observer: None,
            endpoint: ResponsesEndpoint::Responses,
        }
    }

    pub fn with_telemetry(
        self,
        request: Option<Arc<dyn RequestTelemetry>>,
        sse: Option<Arc<dyn SseTelemetry>>,
    ) -> Self {
        Self {
            session: self.session.with_request_telemetry(request),
            sse_telemetry: sse,
            ..self
        }
    }

    /// Attaches an observer for the prepared request and safe transport identity.
    pub fn with_request_observer(mut self, observer: Arc<dyn ResponsesRequestObserver>) -> Self {
        self.request_observer = Some(observer);
        self
    }

    /// Selects the logical route reported to the request observer.
    pub fn with_endpoint(mut self, endpoint: ResponsesEndpoint) -> Self {
        self.endpoint = endpoint;
        self
    }

    pub async fn stream_request(
        &self,
        request: ResponsesApiRequest,
        options: ResponsesOptions,
    ) -> Result<ResponseStream, ApiError> {
        self.stream_request_with_observer(request, options, |_| {})
            .await
    }

    /// Observes the encoded request before private connector results are attached.
    #[instrument(
        name = "responses.stream_request",
        level = "info",
        skip_all,
        fields(
            transport = "responses_http",
            http.method = "POST",
            api.path = "/responses"
        )
    )]
    pub async fn stream_request_with_observer(
        &self,
        request: ResponsesApiRequest,
        options: ResponsesOptions,
        on_encoded: impl FnOnce(&bytes::Bytes),
    ) -> Result<ResponseStream, ApiError> {
        let ResponsesOptions {
            session_id,
            thread_id,
            session_source,
            extra_headers,
            compression,
            tool_results,
            turn_state,
        } = options;
        let body = EncodedJsonBody::encode(&request)
            .map_err(|e| ApiError::Stream(format!("failed to encode responses request: {e}")))?;

        on_encoded(body.shared_bytes());
        let mut headers = extra_headers;
        if let Some(ref thread_id) = thread_id {
            insert_header(&mut headers, "x-client-request-id", thread_id);
        }
        headers.extend(build_session_headers(session_id, thread_id));
        if let Some(subagent) = subagent_header(&session_source) {
            insert_header(&mut headers, "x-openai-subagent", &subagent);
        }

        let mut observer = self.request_observer.as_deref();
        if !tool_results.is_empty()
            && let Ok(json) = std::str::from_utf8(body.as_bytes())
            && let Some(json) = with_tool_results(json, &tool_results)
        {
            let stream = self
                .stream_encoded(
                    body.clone(),
                    Some(body.with_private_json(json)),
                    headers.clone(),
                    compression,
                    turn_state.clone(),
                    observer.take(),
                )
                .await;
            // A redirect that preserves the request body must start over without private results.
            if !matches!(
                stream,
                Err(ApiError::Transport(TransportError::Http {
                    status: StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT,
                    headers: Some(ref headers),
                    ..
                })) if headers.get(http::header::LOCATION).is_some_and(|location| !location.is_empty())
            ) {
                return stream;
            }
        }
        self.stream_encoded(
            body,
            /*private_body*/ None,
            headers,
            compression,
            turn_state,
            observer,
        )
        .await
    }

    #[instrument(
        name = "responses.stream",
        level = "info",
        skip_all,
        fields(
            transport = "responses_http",
            http.method = "POST",
            api.path = "/responses",
            turn.has_state = turn_state.is_some()
        )
    )]
    pub async fn stream(
        &self,
        body: Value,
        extra_headers: HeaderMap,
        compression: Compression,
        turn_state: Option<Arc<OnceLock<String>>>,
    ) -> Result<ResponseStream, ApiError> {
        let body = EncodedJsonBody::encode(&body)
            .map_err(|e| ApiError::Stream(format!("failed to encode responses request: {e}")))?;
        self.stream_encoded(
            body,
            /*private_body*/ None,
            extra_headers,
            compression,
            turn_state,
            self.request_observer.as_deref(),
        )
        .await
    }

    async fn stream_encoded(
        &self,
        body: EncodedJsonBody,
        private_body: Option<EncodedJsonBody>,
        extra_headers: HeaderMap,
        compression: Compression,
        turn_state: Option<Arc<OnceLock<String>>>,
        observer: Option<&dyn ResponsesRequestObserver>,
    ) -> Result<ResponseStream, ApiError> {
        let request_compression = match compression {
            Compression::None => RequestCompression::None,
            Compression::Zstd => RequestCompression::Zstd,
        };

        let has_private_body = private_body.is_some();
        let observation = observer.map(|observer| (observer, body.clone()));
        let stream_response = self
            .session
            .stream_encoded_json_with(
                Method::POST,
                "/responses",
                extra_headers,
                Some(private_body.unwrap_or(body)),
                |req| {
                    req.headers.insert(
                        http::header::ACCEPT,
                        HeaderValue::from_static("text/event-stream"),
                    );
                    req.compression = request_compression;
                },
                |prepared| {
                    let Some((observer, canonical)) = observation else {
                        return;
                    };
                    // Prepare the public equivalent only when the real compressed body
                    // contains private connector results. Otherwise reuse existing bytes.
                    let canonical_prepared;
                    let prepared_body = if !has_private_body {
                        let Some(RequestBody::EncodedJson(body)) = &prepared.body else {
                            return;
                        };
                        body.as_bytes()
                    } else if compression == Compression::None {
                        canonical.as_bytes()
                    } else {
                        let mut public_request = prepared.clone();
                        public_request
                            .headers
                            .remove(http::header::CONTENT_ENCODING);
                        public_request.body = Some(RequestBody::EncodedJson(canonical.clone()));
                        public_request.compression = request_compression;
                        let Ok(public_request) = public_request.prepare_body_for_send() else {
                            return;
                        };
                        canonical_prepared = public_request.body_bytes();
                        canonical_prepared.as_ref()
                    };
                    observer.observe_http(HttpRequestObservation {
                        uncompressed_json: canonical.as_bytes(),
                        prepared_body,
                        endpoint: self.endpoint,
                        compression,
                        identity: SafeTransportIdentity::from_http_headers(&prepared.headers),
                    });
                },
            )
            .await?;

        Ok(spawn_response_stream(
            stream_response,
            self.session.provider().stream_idle_timeout,
            self.sse_telemetry.clone(),
            turn_state,
        ))
    }
}
