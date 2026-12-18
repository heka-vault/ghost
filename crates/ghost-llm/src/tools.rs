//! Wire schemas for model tools (empty for dictation tidy).

use serde_json::{Value, json};

/// What the model API takes as a tool name: `[a-zA-Z0-9_-]{1,64}`.
pub fn tool_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// One tool as the model sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub properties: Value,
    pub required: Vec<String>,
}

impl ToolSchema {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        properties: Value,
        required: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            properties,
            required,
        }
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": self.properties,
            "required": self.required,
        })
    }

    /// The Messages API's shape.
    pub fn anthropic(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "input_schema": self.parameters(),
        })
    }

    /// Chat Completions' shape.
    pub fn openai(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters(),
            },
        })
    }
}

/// The tools offered for one request (empty for dictation tidy).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tools(Vec<ToolSchema>);

impl Tools {
    pub fn new(schemas: Vec<ToolSchema>) -> Self {
        Self(schemas)
    }

    pub fn names(&self) -> Vec<&str> {
        self.0.iter().map(|s| s.name.as_str()).collect()
    }

    pub fn get(&self, name: &str) -> Option<&ToolSchema> {
        self.0.iter().find(|s| s.name == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ToolSchema> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn anthropic(&self) -> Vec<Value> {
        self.0.iter().map(ToolSchema::anthropic).collect()
    }

    pub fn openai(&self) -> Vec<Value> {
        self.0.iter().map(ToolSchema::openai).collect()
    }
}
