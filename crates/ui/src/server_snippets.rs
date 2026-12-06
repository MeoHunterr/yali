use iced::Task;
use yali_core::BackendKind;

use crate::message::{CoordinatorCommand, UiMessage};
use crate::state::AppState;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ServerSnippetTab {
    #[default]
    Curl,
    Python,
    TypeScript,
    OpenCodeEnv,
}

impl ServerSnippetTab {
    pub const ALL: [Self; 4] = [
        Self::Curl,
        Self::Python,
        Self::TypeScript,
        Self::OpenCodeEnv,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Curl => "cURL",
            Self::Python => "Python (OpenAI)",
            Self::TypeScript => "TypeScript",
            Self::OpenCodeEnv => "OpenCode / Claude env",
        }
    }
}

pub fn render_server_snippet(
    tab: ServerSnippetTab,
    port: u16,
    model_id: &str,
    api_key: Option<&str>,
    mask_secret: bool,
) -> String {
    let base_url = format!("http://127.0.0.1:{port}/v1");
    let safe_model = sanitize_snippet_token(model_id, "your-model-id");
    let effective_key = api_key.map(str::trim).filter(|k| !k.is_empty()).map(|k| {
        if mask_secret {
            mask_api_key(k)
        } else {
            sanitize_snippet_token(k, "yali-local")
        }
    });

    match tab {
        ServerSnippetTab::Curl => render_curl(&base_url, &safe_model, effective_key.as_deref()),
        ServerSnippetTab::Python => render_python(&base_url, &safe_model, effective_key.as_deref()),
        ServerSnippetTab::TypeScript => {
            render_typescript(&base_url, &safe_model, effective_key.as_deref())
        }
        ServerSnippetTab::OpenCodeEnv => {
            render_opencode_env(&base_url, &safe_model, effective_key.as_deref())
        }
    }
}

fn render_curl(base_url: &str, model: &str, key: Option<&str>) -> String {
    let auth_line = key.map_or_else(String::new, |k| {
        format!("  -H \"Authorization: Bearer {k}\" \\\n")
    });
    format!(
        "curl {base_url}/chat/completions \\\n\
         {auth_line}  -H \"Content-Type: application/json\" \\\n\
           -d '{{\"model\":\"{model}\",\"messages\":[{{\"role\":\"user\",\"content\":\"Hello!\"}}]}}'"
    )
}

fn render_python(base_url: &str, model: &str, key: Option<&str>) -> String {
    let key_val = key.unwrap_or("yali-local");
    format!(
        "from openai import OpenAI\n\n\
         client = OpenAI(base_url=\"{base_url}\", api_key=\"{key_val}\")\n\
         resp = client.chat.completions.create(\n\
             model=\"{model}\",\n\
             messages=[{{\"role\": \"user\", \"content\": \"Hello!\"}}],\n\
         )\n\
         print(resp.choices[0].message.content)"
    )
}

fn render_typescript(base_url: &str, model: &str, key: Option<&str>) -> String {
    let key_val = key.unwrap_or("yali-local");
    format!(
        "import OpenAI from \"openai\";\n\n\
         const client = new OpenAI({{ baseURL: \"{base_url}\", apiKey: \"{key_val}\" }});\n\
         const res = await client.chat.completions.create({{\n\
           model: \"{model}\",\n\
           messages: [{{ role: \"user\", content: \"Hello!\" }}],\n\
         }});\n\
         console.log(res.choices[0].message.content);"
    )
}

fn render_opencode_env(base_url: &str, model: &str, key: Option<&str>) -> String {
    let key_val = key.unwrap_or("yali-local");
    format!(
        "export OPENAI_BASE_URL=\"{base_url}\"\n\
         export OPENAI_API_KEY=\"{key_val}\"\n\
         export OPENAI_MODEL=\"{model}\"\n\
         export ANTHROPIC_BASE_URL=\"{base_url}\"\n\
         export ANTHROPIC_API_KEY=\"{key_val}\""
    )
}

fn mask_api_key(key: &str) -> String {
    let prefix: String = key.chars().take(8).collect();
    if key.chars().count() <= 8 {
        "••••••••".to_owned()
    } else {
        format!("{prefix}••••••••")
    }
}

fn sanitize_snippet_token(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '"' | '\'' | '\\' | '\n' | '\r'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

impl AppState {
    pub fn preferred_server_model_id(&self) -> Option<&str> {
        if let Some(active) = self.active_model()
            && active.backend == BackendKind::LlamaServerLocal
        {
            return Some(active.id.as_str());
        }
        self.models
            .iter()
            .find(|m| m.backend == BackendKind::LlamaServerLocal)
            .map(|m| m.id.as_str())
    }

    pub(crate) fn copy_server_endpoint(&mut self) -> Task<UiMessage> {
        let url = self.server.endpoint_url();
        self.server.copied_endpoint = true;
        self.show_notice(format!("Copied endpoint URL: {url}"));
        iced::clipboard::write(url)
    }

    pub(crate) fn copy_server_api_key(&mut self) -> Task<UiMessage> {
        let key = self.server.api_key_input.trim().to_owned();
        if key.is_empty() {
            return Task::none();
        }
        self.server.copied_api_key = true;
        self.show_notice("Copied Model Server API key");
        iced::clipboard::write(key)
    }

    pub(crate) fn copy_server_snippet(&mut self) -> Task<UiMessage> {
        let model = self
            .preferred_server_model_id()
            .unwrap_or("your-model-id")
            .to_owned();
        let snippet = render_server_snippet(
            self.server.snippet_tab,
            self.server.effective_port(),
            &model,
            self.server.effective_api_key(),
            false,
        );
        self.server.copied_snippet = true;
        self.show_notice(format!(
            "Copied {} snippet",
            self.server.snippet_tab.label()
        ));
        iced::clipboard::write(snippet)
    }

    pub(crate) fn trigger_server_test_request(&mut self) {
        if !self.server.status.running || self.server.test_in_flight {
            return;
        }
        let Some(model_id) = self.preferred_server_model_id().map(str::to_owned) else {
            self.show_error("Install at least one local GGUF model before sending a test request.");
            return;
        };
        self.server.test_in_flight = true;
        self.server.last_test_summary = None;
        self.dispatch(CoordinatorCommand::SendServerTestRequest { model_id });
    }
}
