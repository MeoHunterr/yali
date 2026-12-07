use crate::settings_state::{SettingsCategory, settings_card_matches};

pub(crate) struct SettingsCardMeta {
    pub id: &'static str,
    pub category: SettingsCategory,
    pub keywords: &'static [&'static str],
}

pub(crate) const SETTINGS_CARDS: &[SettingsCardMeta] = &[
    SettingsCardMeta {
        id: "app_info",
        category: SettingsCategory::General,
        keywords: &[
            "general", "version", "updates", "release", "github", "build", "about",
        ],
    },
    SettingsCardMeta {
        id: "workflow",
        category: SettingsCategory::General,
        keywords: &[
            "general",
            "workflow",
            "downloads",
            "popover",
            "preload",
            "confirm",
            "delete",
        ],
    },
    SettingsCardMeta {
        id: "storage",
        category: SettingsCategory::General,
        keywords: &[
            "general",
            "storage",
            "models",
            "directory",
            "folder",
            "logs",
            "data",
            "path",
        ],
    },
    SettingsCardMeta {
        id: "theme",
        category: SettingsCategory::Appearance,
        keywords: &["appearance", "theme", "dark", "light", "graphite", "paper"],
    },
    SettingsCardMeta {
        id: "typography",
        category: SettingsCategory::Appearance,
        keywords: &[
            "appearance",
            "chat",
            "font",
            "scale",
            "size",
            "layout",
            "bubble",
            "block",
            "width",
            "density",
        ],
    },
    SettingsCardMeta {
        id: "streaming_ux",
        category: SettingsCategory::Appearance,
        keywords: &[
            "appearance",
            "streaming",
            "scroll",
            "reasoning",
            "think",
            "collapse",
            "markdown",
            "plaintext",
            "telemetry",
            "ttft",
            "tok/s",
        ],
    },
    SettingsCardMeta {
        id: "context_policy",
        category: SettingsCategory::ModelDefaults,
        keywords: &[
            "model", "defaults", "context", "length", "ctx", "window", "maximum", "vram",
        ],
    },
    SettingsCardMeta {
        id: "generation_defaults",
        category: SettingsCategory::ModelDefaults,
        keywords: &[
            "model",
            "defaults",
            "system",
            "prompt",
            "temperature",
            "top_p",
            "min_p",
            "sampling",
            "thinking",
        ],
    },
    SettingsCardMeta {
        id: "vision_limits",
        category: SettingsCategory::ModelDefaults,
        keywords: &[
            "model",
            "defaults",
            "vision",
            "image",
            "dimension",
            "resolution",
            "attachment",
        ],
    },
    SettingsCardMeta {
        id: "runtime_engine",
        category: SettingsCategory::Runtime,
        keywords: &[
            "runtime",
            "engine",
            "llama",
            "llama-server",
            "vulkan",
            "cuda",
            "cpu",
            "binary",
            "install",
        ],
    },
    SettingsCardMeta {
        id: "lifecycle_ttl",
        category: SettingsCategory::Runtime,
        keywords: &[
            "runtime",
            "lifecycle",
            "ttl",
            "idle",
            "evict",
            "unload",
            "startup",
            "eject",
            "exit",
            "vram",
        ],
    },
    SettingsCardMeta {
        id: "engine_logs",
        category: SettingsCategory::Runtime,
        keywords: &[
            "runtime",
            "logs",
            "stderr",
            "diagnostics",
            "verbosity",
            "tail",
        ],
    },
    SettingsCardMeta {
        id: "hardware_threads",
        category: SettingsCategory::Hardware,
        keywords: &["hardware", "gpu", "cpu", "vram", "ram", "cores", "threads"],
    },
    SettingsCardMeta {
        id: "vram_saver",
        category: SettingsCategory::Hardware,
        keywords: &[
            "hardware",
            "vram",
            "saver",
            "flash",
            "attention",
            "kv",
            "cache",
            "quantization",
            "q8_0",
            "q4_0",
        ],
    },
    SettingsCardMeta {
        id: "memory_guardrail",
        category: SettingsCategory::Hardware,
        keywords: &[
            "hardware",
            "memory",
            "guardrail",
            "overload",
            "strict",
            "balanced",
            "relaxed",
        ],
    },
    SettingsCardMeta {
        id: "hf_integration",
        category: SettingsCategory::Integrations,
        keywords: &[
            "integrations",
            "hugging",
            "face",
            "hub",
            "token",
            "hf_token",
            "gated",
        ],
    },
    SettingsCardMeta {
        id: "remote_providers",
        category: SettingsCategory::Integrations,
        keywords: &[
            "integrations",
            "remote",
            "ollama",
            "openai",
            "endpoint",
            "ping",
            "api",
            "key",
        ],
    },
    SettingsCardMeta {
        id: "local_server_defaults",
        category: SettingsCategory::Integrations,
        keywords: &[
            "integrations",
            "server",
            "local",
            "autostart",
            "api",
            "port",
            "launch",
        ],
    },
];

pub fn matching_settings_card_ids(query: &str) -> Vec<&'static str> {
    SETTINGS_CARDS
        .iter()
        .filter(|meta| settings_card_matches(query, meta.keywords))
        .map(|meta| meta.id)
        .collect()
}
