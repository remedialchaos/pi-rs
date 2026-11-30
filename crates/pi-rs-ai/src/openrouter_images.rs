use reqwest::Method;
use serde_json::{Map, Value, json};

use crate::error::{Error, Result};
use crate::http::{HttpRequest, abortable, endpoint, payload, request_headers, send};
use crate::model::{ImageModel, ModelInputModality};
use crate::openai_completions::apply_openrouter_cost;
use crate::request::{ProviderHeaders, ProviderRequestOptions};
use crate::types::{
    AssistantImages, ImageContent, ImagesContext, InputContent, StopReason, Usage, unix_millis,
};

#[derive(Clone, Default)]
pub struct ImagesOptions {
    pub request: ProviderRequestOptions<ImageModel>,
    pub aspect_ratio: Option<String>,
    pub size: Option<String>,
    pub session_id: Option<String>,
    pub metadata: Option<Map<String, Value>>,
}

impl From<ProviderRequestOptions<ImageModel>> for ImagesOptions {
    fn from(request: ProviderRequestOptions<ImageModel>) -> Self {
        Self {
            request,
            ..Self::default()
        }
    }
}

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
    if let Err(error) = generate(&mut output, model, context, options).await {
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

async fn generate(
    output: &mut AssistantImages,
    model: &ImageModel,
    ctx: &ImagesContext,
    options: &ImagesOptions,
) -> Result<()> {
    let request_options = &options.request;
    let api_key = request_options
        .api_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Auth(format!("No API key for provider: {}", model.provider)))?;
    let content = ctx
        .input
        .iter()
        .map(|item| match item {
            InputContent::Text(text) => json!({"type":"text","text":text.text}),
            InputContent::Image(image) => {
                json!({"type":"image_url", "image_url": {"url": image_data_url(image)}})
            }
        })
        .collect::<Vec<_>>();
    let modalities: &[&str] = if model.output.contains(&ModelInputModality::Text) {
        &["image", "text"]
    } else {
        &["image"]
    };
    let mut body = json!({"model":model.id, "messages":[{"role":"user", "content":content}], "stream":false,"modalities":modalities});
    let mut image_config = serde_json::Map::new();
    for (key, value) in [
        ("aspect_ratio", &options.aspect_ratio),
        ("image_size", &options.size),
    ] {
        if let Some(value) = value.as_ref().filter(|value| !value.is_empty()) {
            image_config.insert(key.to_owned(), json!(value));
        }
    }
    if !image_config.is_empty() {
        body["image_config"] = Value::Object(image_config);
    }
    let body = payload(body, model, request_options).await?;
    let defaults = ProviderHeaders::from([
        ("Authorization".into(), Some(format!("Bearer {api_key}"))),
        ("Content-Type".into(), Some("application/json".into())),
    ]);
    let request = HttpRequest {
        method: Method::POST,
        url: endpoint(&model.base_url, "chat/completions")?,
        headers: request_headers(&model.base, request_options, defaults)?,
        body: Some(serde_json::to_vec(&body)?),
        error_label: "OpenRouter Images API error".into(),
        force_http1: false,
        default_retries: 0,
        no_retry_statuses: Vec::new(),
    };
    let response = send(request, model, request_options).await?;
    let value = abortable(&request_options.signal, async {
        Ok(response.json::<Value>().await?)
    })
    .await?;
    output.response_id = value["id"].as_str().map(str::to_owned);
    if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
        output.usage = Some(image_usage(usage, model));
    }
    let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
    else {
        output.stop_reason = StopReason::Error;
        output.error_message = Some(
            format_openrouter_error(&value["error"])
                .unwrap_or_else(|| "Provider returned no choices".to_owned()),
        );
        return Ok(());
    };
    if let Some(error) = format_openrouter_error(&choice["error"])
        .or_else(|| format_openrouter_error(&value["error"]))
    {
        output.stop_reason = StopReason::Error;
        output.error_message = Some(error);
        return Ok(());
    }
    if let Some(finish_reason) = choice
        .get("finish_reason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.is_empty() && *reason != "stop" && *reason != "end")
    {
        output.stop_reason = StopReason::Error;
        let native_reason = choice
            .get("native_finish_reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|reason| !reason.is_empty());
        output.error_message = Some(match native_reason {
            Some(native) if native != finish_reason => {
                format!("Provider finish_reason: {finish_reason} (native_finish_reason: {native})")
            }
            _ => format!("Provider finish_reason: {finish_reason}"),
        });
        return Ok(());
    }
    let message = &choice["message"];
    if let Some(text) = message["content"].as_str().filter(|s| !s.is_empty()) {
        output.output.push(InputContent::Text(text.into()));
    }
    for image in message["images"].as_array().into_iter().flatten() {
        let url = image["image_url"]
            .as_str()
            .or_else(|| image["image_url"]["url"].as_str());
        let Some((mime, data)) = url
            .and_then(|u| u.strip_prefix("data:"))
            .and_then(|u| u.split_once(";base64,"))
        else {
            continue;
        };
        if !mime.is_empty()
            && !mime.contains(';')
            && !data.is_empty()
            && !data.contains(['\r', '\n'])
        {
            output.output.push(InputContent::Image(ImageContent {
                kind: Default::default(),
                data: data.to_owned(),
                mime_type: mime.to_owned(),
            }));
        }
    }
    Ok(())
}

fn format_openrouter_error(error: &Value) -> Option<String> {
    let obj = error.as_object()?;
    if let Some(message) = obj
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        return Some(message.to_owned());
    }
    let code = obj.get("code")?;
    let formatted = match code {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!formatted.is_empty()).then(|| format!("Provider error ({formatted})"))
}

fn image_usage(raw: &Value, model: &ImageModel) -> Usage {
    let prompt = raw["prompt_tokens"].as_f64().unwrap_or(0.0);
    let details = &raw["prompt_tokens_details"];
    let write = details["cache_write_tokens"].as_f64().unwrap_or(0.0);
    let cached = details["cached_tokens"].as_f64().unwrap_or(0.0);
    let read = if write > 0.0 {
        (cached - write).max(0.0)
    } else {
        cached
    };
    let input = (prompt - read - write).max(0.0);
    let output = raw["completion_tokens"].as_f64().unwrap_or(0.0);
    let completion_details = &raw["completion_tokens_details"];
    let reasoning = completion_details["reasoning_tokens"]
        .as_f64()
        .unwrap_or(0.0);
    let image_output = completion_details["image_tokens"].as_f64();
    let mut usage = Usage {
        input,
        output,
        cache_read: read,
        cache_write: write,
        reasoning: Some(reasoning),
        image_output,
        total_tokens: input + output + read + write,
        ..Usage::default()
    };
    usage.calculate_cost(&model.cost);
    apply_openrouter_cost(&mut usage, raw);
    usage
}

pub(crate) fn image_data_url(image: &ImageContent) -> String {
    format!("data:{};base64,{}", image.mime_type, image.data)
}
