use reqwest::Client;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("api error ({status}): {message}")]
    Api { status: u16, message: String },

    #[error("invalid response: {0}")]
    InvalidResponse(String),

    #[error("ai not configured: {0}")]
    NotConfigured(String),
}

pub type Result<T> = std::result::Result<T, AiError>;

/// OpenAI-compatible BYOK / local Ollama configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiConfig {
    pub enabled: bool,
    /// e.g. OpenAI compatible `/v1` endpoint or local Ollama `/v1`
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    /// Optional OpenAI-compatible `/v1/embeddings` model (e.g. `text-embedding-3-small`, `nomic-embed-text`, `bge-m3`)
    #[serde(default)]
    pub embedding_model: String,
    /// When enabled, idle edits automatically extract semantic keywords & tags in the background
    #[serde(default)]
    pub auto_background_organize: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            embedding_model: String::new(),
            auto_background_organize: false,
        }
    }
}

#[derive(Serialize)]
struct EmbeddingRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    temperature: f32,
    messages: Vec<ChatMessage<'a>>,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMessage,
}

#[derive(Deserialize)]
struct ChatChoiceMessage {
    content: String,
}

pub struct OpenAiCompatibleClient {
    client: Client,
    config: AiConfig,
}

impl OpenAiCompatibleClient {
    pub fn new(config: AiConfig) -> Result<Self> {
        if !config.enabled {
            return Err(AiError::NotConfigured("请先在设置中启用 AI 能力".to_string()));
        }
        if config.base_url.trim().is_empty() || config.model.trim().is_empty() {
            return Err(AiError::NotConfigured(
                "请先配置 API Base URL 和模型名称".to_string(),
            ));
        }
        let client = Client::builder()
            .user_agent("Markia/0.2")
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(90))
            .build()?;
        Ok(Self { client, config })
    }

    async fn chat(&self, system_prompt: &str, user_prompt: &str) -> Result<String> {
        let endpoint = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );

        let payload = ChatRequest {
            model: self.config.model.trim(),
            temperature: 0.2,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: user_prompt,
                },
            ],
        };

        let mut req = self.client.post(&endpoint).json(&payload);
        if !self.config.api_key.trim().is_empty() {
            req = req.bearer_auth(self.config.api_key.trim());
        }

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::Api {
                status: status.as_u16(),
                message: text.chars().take(300).collect(),
            });
        }

        let parsed: ChatResponse = resp.json().await?;
        parsed
            .choices
            .into_iter()
            .next()
            .map(|c| c.message.content.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AiError::InvalidResponse("empty choices in response".to_string()))
    }

    /// Generate a concise Chinese bullet summary for a Markdown note.
    pub async fn summarize_note(&self, title: &str, content: &str) -> Result<String> {
        let truncated: String = content.chars().take(6000).collect();
        let prompt = format!("标题：{}\n\n正文：\n{}", title, truncated);
        self.chat(
            "你是个人知识库助手。请用简洁中文输出 3-5 条核心要点摘要，每条不超过 40 字，不要寒暄或多余解释。",
            &prompt,
        )
        .await
    }

    /// Extract 3-8 semantic keywords for search boosting (including synonyms not verbatim in text).
    pub async fn extract_semantic_keywords(
        &self,
        title: &str,
        content: &str,
    ) -> Result<Vec<String>> {
        let truncated: String = content.chars().take(5000).collect();
        let prompt = format!("标题：{}\n\n正文：\n{}", title, truncated);
        let raw = self
            .chat(
                "你是知识库检索优化助手。请提取 3-8 个最利于全文检索的语义关键词（可补齐同义概念词），严格只返回 JSON 字符串数组，例如 [\"离线优先\", \"三方合并\"]。",
                &prompt,
            )
            .await?;

        Ok(parse_keyword_array(&raw))
    }

    /// Invisible AI Organizer: suggest 2-5 concise topic tags, reusing existing Vault tags where appropriate
    /// to prevent tag sprawl.
    pub async fn suggest_tags(
        &self,
        title: &str,
        content: &str,
        existing_vault_tags: &[String],
    ) -> Result<Vec<String>> {
        let truncated: String = content.chars().take(4500).collect();
        let taxonomy_hint = if existing_vault_tags.is_empty() {
            String::new()
        } else {
            let sample: Vec<&str> = existing_vault_tags
                .iter()
                .take(40)
                .map(|s| s.as_str())
                .collect();
            format!("\n当前知识库已有标签（优先复用语义匹配的已有标签）：[{}]", sample.join(", "))
        };
        let prompt = format!("标题：{}\n{}\n\n正文：\n{}", title, taxonomy_hint, truncated);
        let raw = self
            .chat(
                "你是个人知识库隐形整理员。请为该笔记推荐 2-5 个高价值分类标签（不带 # 号，尽量简短规范），严格只返回 JSON 字符串数组，例如 [\"架构设计\", \"SpringSecurity\"]。",
                &prompt,
            )
            .await?;

        Ok(parse_keyword_array(&raw)
            .into_iter()
            .map(|t| t.trim_start_matches('#').replace(' ', "-"))
            .filter(|t| !t.is_empty() && t.chars().count() <= 24)
            .take(5)
            .collect())
    }

    /// Batch-compute neural embeddings via OpenAI-compatible `/v1/embeddings` (supports OpenAI, Ollama, vLLM, SiliconFlow, etc.).
    /// Returns `(normalized_model_id, vectors)` where `normalized_model_id` is prefixed with `emb:`.
    pub async fn embed_texts(&self, inputs: &[String]) -> Result<(String, Vec<Vec<f32>>)> {
        let emb_model = self.config.embedding_model.trim();
        if emb_model.is_empty() {
            return Err(AiError::NotConfigured(
                "尚未配置 Embedding 向量模型（可在设置中填写如 text-embedding-3-small 或 nomic-embed-text）"
                    .to_string(),
            ));
        }
        if inputs.is_empty() {
            return Ok((format!("emb:{}", emb_model), Vec::new()));
        }

        let endpoint = format!(
            "{}/embeddings",
            self.config.base_url.trim_end_matches('/')
        );
        let payload = EmbeddingRequest {
            model: emb_model,
            input: inputs,
        };

        let mut req = self.client.post(&endpoint).json(&payload);
        if !self.config.api_key.trim().is_empty() {
            req = req.bearer_auth(self.config.api_key.trim());
        }

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::Api {
                status: status.as_u16(),
                message: text.chars().take(300).collect(),
            });
        }

        let mut parsed: EmbeddingResponse = resp.json().await?;
        if parsed.data.len() != inputs.len() {
            return Err(AiError::InvalidResponse(format!(
                "expected {} embeddings, received {}",
                inputs.len(),
                parsed.data.len()
            )));
        }
        parsed.data.sort_by_key(|d| d.index);
        let vecs = parsed.data.into_iter().map(|d| d.embedding).collect();
        Ok((format!("emb:{}", emb_model), vecs))
    }
}

pub fn parse_keyword_array(raw: &str) -> Vec<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    if let Ok(arr) = serde_json::from_str::<Vec<String>>(trimmed) {
        return arr
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s.chars().count() <= 32)
            .take(8)
            .collect();
    }

    trimmed
        .split([',', '，', '\n', '、'])
        .map(|s| s.trim().trim_matches(|c| c == '-' || c == '"' || c == '[' || c == ']').trim().to_string())
        .filter(|s| s.chars().count() >= 2 && s.chars().count() <= 32)
        .take(8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_fallback_keyword_lists() {
        let json_out = "```json\n[\"离线优先\", \"Local-First\", \"三方合并\"]\n```";
        assert_eq!(
            parse_keyword_array(json_out),
            vec!["离线优先", "Local-First", "三方合并"]
        );

        let csv_out = "离线优先，三方合并, BYOS";
        assert_eq!(
            parse_keyword_array(csv_out),
            vec!["离线优先", "三方合并", "BYOS"]
        );
    }
}
