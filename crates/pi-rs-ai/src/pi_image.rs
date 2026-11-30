use reqwest::Method;
use serde_json::{Map, Value, json};

use crate::error::{Error, Result};
use crate::http::{HttpRequest, abortable, endpoint, payload, request_headers, send};
use crate::model::{ImageApi, ImageModel, ModelInputModality};
use crate::openrouter_images::ImagesOptions;
use crate::pi_decision::parse_pi_usage;
use crate::request::ProviderHeaders;
use crate::types::{
    AssistantImages, ImageContent, ImagesContext, InputContent, StopReason, unix_millis,
};

const LABEL: &str = "Pi Image";

pub async fn generate_images(
    model: &ImageModel,
    context: &ImagesContext,
    options: &ImagesOptions,
) -> AssistantImages {
    let mut output = AssistantImages {
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.clone(),
        output: Vec::new(),
        response_id: None,
        usage: None,
        stop_reason: StopReason::Stop,
        error_message: None,
        timestamp: unix_millis(),
    };
    if let Err(error) = run(&mut output, model, context, options).await {
        output.output.clear();
        output.stop_reason =
            if options.request.signal.is_cancelled() || matches!(error, Error::Aborted) {
                StopReason::Aborted
            } else {
                StopReason::Error
            };
        output.error_message = Some(error.to_string());
    }
    output
}

fn parse_output(value: &Value) -> Result<Vec<InputContent>> {
    let items = value
        .as_array()
        .ok_or_else(|| Error::Protocol(format!("{LABEL} returned an unexpected response")))?;
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let obj = item.as_object().ok_or_else(|| {
                Error::Protocol(format!(
                    "{LABEL} returned an invalid output block at index {index}"
                ))
            })?;
            match obj.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = obj.get("text").and_then(Value::as_str).ok_or_else(|| {
                        Error::Protocol(format!(
                            "{LABEL} returned an invalid text block at index {index}"
                        ))
                    })?;
                    Ok(InputContent::Text(text.into()))
                }
                Some("image") => {
                    let data = obj
                        .get("data")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    let mime_type = obj
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty());
                    match (data, mime_type) {
                        (Some(data), Some(mime_type)) => Ok(InputContent::Image(ImageContent {
                            kind: Default::default(),
                            data: data.to_owned(),
                            mime_type: mime_type.to_owned(),
                        })),
                        _ => Err(Error::Protocol(format!(
                            "{LABEL} returned an invalid image block at index {index}"
                        ))),
                    }
                }
                _ => Err(Error::Protocol(format!(
                    "{LABEL} returned an unknown output block type at index {index}"
                ))),
            }
        })
        .collect()
}

async fn run(
    output: &mut AssistantImages,
    model: &ImageModel,
    context: &ImagesContext,
    options: &ImagesOptions,
) -> Result<()> {
    if model.api != ImageApi::PiImage {
        return Err(Error::Protocol(format!(
            "Unsupported image API: {}",
            model.api
        )));
    }
    let has_input_images = context
        .input
        .iter()
        .any(|item| matches!(item, InputContent::Image(_)));
    if has_input_images && !model.input.contains(&ModelInputModality::Image) {
        return Err(Error::Protocol(format!(
            "{LABEL} model {} does not support image input",
            model.id
        )));
    }
    let request_options = &options.request;
    let api_key = request_options
        .api_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth(format!("No API key for provider: {}", model.provider)))?;
    let url = endpoint(&model.base_url, "image")?;
    let mut wire_options = Map::new();
    if let Some(aspect_ratio) = options.aspect_ratio.as_ref() {
        wire_options.insert("aspectRatio".into(), json!(aspect_ratio));
    }
    if let Some(size) = options.size.as_ref() {
        wire_options.insert("size".into(), json!(size));
    }
    if let Some(session_id) = options.session_id.as_ref() {
        wire_options.insert("sessionId".into(), json!(session_id));
    }
    if let Some(metadata) = options.metadata.as_ref() {
        wire_options.insert("metadata".into(), Value::Object(metadata.clone()));
    }
    let mut request_body = json!({
        "model": model.id,
        "context": { "input": context.input },
    });
    if !wire_options.is_empty() {
        request_body["options"] = Value::Object(wire_options);
    }
    let body = payload(request_body, model, request_options).await?;
    let default_headers = ProviderHeaders::from([
        ("authorization".into(), Some(format!("Bearer {api_key}"))),
        ("content-type".into(), Some("application/json".into())),
    ]);
    let request = HttpRequest {
        method: Method::POST,
        url,
        headers: request_headers(&model.base, request_options, default_headers)?,
        body: Some(serde_json::to_vec(&body)?),
        error_label: format!("{LABEL} error"),
        force_http1: false,
        default_retries: 2,
        no_retry_statuses: Vec::new(),
    };
    let response = send(request, model, request_options).await?;
    let body = abortable(&request_options.signal, async {
        Ok(response.json::<Value>().await?)
    })
    .await?;
    if !body.is_object() {
        return Err(Error::Protocol(format!(
            "{LABEL} returned an unexpected response"
        )));
    }
    output.response_id = body["responseId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(usage) = parse_pi_usage(&body["usage"], &model.cost) {
        output.usage = Some(usage);
    }
    output.output = parse_output(&body["output"])?;
    Ok(())
}
