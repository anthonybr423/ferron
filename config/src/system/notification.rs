use serde_json::Value;

use crate::error::{Error, Result};

/// A native desktop notification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

impl Notification {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: String::new(),
        }
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    /// Builds a notification from `notification.show` IPC parameters.
    pub fn from_params(params: &Value) -> std::result::Result<Self, String> {
        let title = params["title"]
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .ok_or("notification.show requires a non-empty `title`")?;
        let body = params["body"].as_str().unwrap_or_default();
        Ok(Self::new(title).body(body))
    }

    pub fn show(&self) -> Result<()> {
        notify_rust::Notification::new()
            .summary(&self.title)
            .body(&self.body)
            .show()
            .map(|_| ())
            .map_err(|error| Error::Notification(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_title_and_body() {
        let notification =
            Notification::from_params(&json!({ "title": "Hi", "body": "There" })).unwrap();
        assert_eq!(notification, Notification::new("Hi").body("There"));
    }

    #[test]
    fn body_is_optional() {
        let notification = Notification::from_params(&json!({ "title": "Hi" })).unwrap();
        assert_eq!(notification.body, "");
    }

    #[test]
    fn rejects_missing_or_blank_title() {
        assert!(Notification::from_params(&json!({})).is_err());
        assert!(Notification::from_params(&json!({ "title": "  " })).is_err());
    }
}
