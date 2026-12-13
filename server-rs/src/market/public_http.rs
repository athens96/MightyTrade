//! Size limits also apply to chunked responses without a Content-Length.
use reqwest::{RequestBuilder, Response};
use serde_json::Value;

pub(super) async fn read_limited(mut response: Response, limit: usize) -> Option<Vec<u8>> {
    if !response.status().is_success()
        || response.content_length().is_some_and(|n| n > limit as u64)
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit - data.len() {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

pub(super) async fn json(request: RequestBuilder) -> Option<Value> {
    let bytes = read_limited(request.send().await.ok()?, 1_048_576).await?;
    serde_json::from_slice(&bytes).ok()
}
