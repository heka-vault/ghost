//! Native System One assets. The core confirmation client only sends text.
use super::*;
use async_trait::async_trait;
use ghost_core::jev::TYPESAFE_URL;
use zeroize::Zeroizing;

const MODEL: &str = "jev-1.14.0";

struct Native {
    key: Zeroizing<String>,
    http: reqwest::Client,
}

/// Already resolved secrets only. Choose once, never replay data to a second
/// provider after a timeout, rejection or uncertain answer.
pub fn client(typesafe: Option<&str>, router: Option<&str>) -> Result<Box<dyn Jev>, JevError> {
    if let Some(key) = typesafe.filter(|k| !k.trim().is_empty()) {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_millis(500))
            .build()
            .map_err(|_| JevError::Client("TLS setup failed".into()))?;
        return Ok(Box::new(Native {
            key: Zeroizing::new(key.to_owned()),
            http,
        }));
    }
    Ok(Box::new(openrouter(
        router
            .filter(|k| !k.trim().is_empty())
            .ok_or(JevError::NoKey)?,
    )?))
}

fn body(state: Value, questions: Map<String, Value>) -> Option<Value> {
    let parts = state.as_array()?;
    let text = parts.first()?.as_str()?;
    let mut values = vec![Value::String(text.to_owned())];
    let mut assets = Map::new();
    for (n, part) in parts[1..].iter().enumerate() {
        let reference = format!("ghost-crop-{n}-asset");
        // TypeSafe replaces even substrings of untrusted state.
        if text.contains(&reference) || n > 1 {
            return None;
        }
        let data = part["image_url"]["url"]
            .as_str()?
            .strip_prefix("data:image/png;base64,")?;
        assets.insert(
            reference.clone(),
            json!({"type":"image","format":"png","data_base64":data}),
        );
        values.push(Value::String(reference));
    }
    let mut body = json!({"model":MODEL,"state":values,"questions":questions});
    if !assets.is_empty() {
        body["assets"] = Value::Object(assets);
    }
    Some(body)
}

#[async_trait]
impl Jev for Native {
    fn model(&self) -> &str {
        MODEL
    }

    async fn ask(&self, state: Value, questions: Map<String, Value>) -> Result<Value, JevError> {
        let payload = body(state, questions).ok_or(JevError::MalformedJson)?;
        let mut request = self.http.post(TYPESAFE_URL).bearer_auth(self.key.as_str());
        if payload.get("assets").is_some() {
            request = request.header("TypeSafe-Danger-Zone-Images", "true");
        }
        let start = Instant::now();
        let mut response = request
            .json(&payload)
            .send()
            .await
            .map_err(|_| JevError::Transport("request"))?;
        if !response.status().is_success() {
            return Err(JevError::Status(response.status().as_u16()));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| JevError::Transport("response"))?
        {
            if bytes.len() + chunk.len() > 64 * 1024 {
                return Err(JevError::MalformedJson);
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut data: Value =
            serde_json::from_slice(&bytes).map_err(|_| JevError::MalformedJson)?;
        if !data["answers"].is_object() {
            return Err(JevError::MissingAnswers);
        }
        data["seconds"] = json!(start.elapsed().as_secs_f64());
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assets_are_ordered_and_cannot_be_referenced_in_text() {
        let frame = json!({"image_url":{"url":"data:image/png;base64,QQ=="}});
        for (state, valid) in [
            (json!(["{}", frame, frame]), true),
            (json!(["ghost-crop-1-asset", frame, frame]), false),
            (json!(["{}", frame, frame, frame]), false),
        ] {
            let result = body(state.clone(), Map::new());
            assert_eq!(result.is_some(), valid, "{state}");
            if let Some(data) = result {
                assert_eq!(
                    data["state"],
                    json!(["{}", "ghost-crop-0-asset", "ghost-crop-1-asset"])
                );
                assert_eq!(data["assets"]["ghost-crop-0-asset"]["data_base64"], "QQ==");
            }
        }
        assert!(
            body(json!(["{}"]), Map::new())
                .unwrap()
                .get("assets")
                .is_none()
        );
    }
}
