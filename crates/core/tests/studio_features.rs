#![allow(clippy::too_many_lines)]

use std::error::Error;

use yali_core::{
    AppCommand, ChatMessage, ContextLevel, Conversation, ConversationId, CoreError, ExportFormat,
    GenerationParams, ImageAttachment, MessageId, PendingAttachment, Role, SamplingProfile,
    SystemPromptPreset, TextAttachment, ThemeMode, estimate_context_meter,
    export_conversation_json, export_conversation_markdown, format_prompt_with_attachments,
    sanitize_export_filename,
};

#[test]
fn attachments_encode_images_and_escape_fenced_blocks() -> Result<(), Box<dyn Error>> {
    let png_bytes = [0x89_u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let img = ImageAttachment::from_bytes("diagram.png", &png_bytes)?;
    img.validate()?;
    assert_eq!(img.mime_type, "image/png");
    assert!(img.data_url().starts_with("data:image/png;base64,"));

    assert!(matches!(
        ImageAttachment::from_bytes("archive.zip", &png_bytes),
        Err(CoreError::Validation(_))
    ));
    assert!(matches!(
        ImageAttachment::from_bytes("empty.webp", &[]),
        Err(CoreError::Validation(_))
    ));

    let rust_file =
        TextAttachment::from_utf8("src/lib.rs", "pub fn add(a: i32, b: i32) -> i32 { a + b }")?;
    let md_file = TextAttachment::from_utf8("README.md", "Example:\n```rust\nlet x = 1;\n```")?;
    let formatted = format_prompt_with_attachments("Review both files.", &[rust_file, md_file]);
    assert!(formatted.contains("### File: `src/lib.rs`\n```rust\n"));
    assert!(formatted.contains("### File: `README.md`\n````markdown\n"));
    assert!(formatted.ends_with("Review both files."));
    Ok(())
}

#[test]
fn builtins_context_meter_and_fork_truncate_invariants() -> Result<(), Box<dyn Error>> {
    for preset in SystemPromptPreset::builtin_presets() {
        preset.validate()?;
    }
    let profiles = SamplingProfile::builtin_profiles();
    assert_eq!(profiles.len(), 3);
    for profile in &profiles {
        profile.validate()?;
        let mut params = GenerationParams::default();
        profile.apply_to(&mut params);
        assert!(profile.matches_params(&params));
    }

    let mut params = GenerationParams {
        context_length: 100,
        system_prompt: Some("You are terse.".to_owned()),
        ..GenerationParams::default()
    };
    let green = estimate_context_meter(&params, &[], "Hi", &[]);
    assert_eq!(green.level, ContextLevel::Normal);

    let amber = estimate_context_meter(&params, &[], &"x".repeat(260), &[]);
    assert_eq!(amber.level, ContextLevel::Warning);

    let img = ImageAttachment::from_bytes("shot.webp", &[1, 2, 3, 4])?;
    let red = estimate_context_meter(
        &params,
        &[],
        "Inspect",
        &[PendingAttachment::Image(img.clone())],
    );
    assert_eq!(red.level, ContextLevel::Critical);

    params.context_length = 4096;
    let conv_id = ConversationId::new("conv-root")?;
    let m1_id = MessageId::new("m1")?;
    let m2_id = MessageId::new("m2")?;
    let m3_id = MessageId::new("m3")?;
    let mut conv = Conversation {
        id: conv_id.clone(),
        title: "Branching Chat".to_owned(),
        model_id: Some("qwen-vl".to_owned()),
        params,
        messages: vec![
            ChatMessage {
                id: m1_id.clone(),
                conversation_id: conv_id.clone(),
                role: Role::User,
                content: "Turn 1".to_owned(),
                images: vec![img],
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 10,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: m2_id.clone(),
                conversation_id: conv_id.clone(),
                role: Role::Assistant,
                content: "Reply 1".to_owned(),
                images: Vec::new(),
                reasoning_content: Some("Think 1".to_owned()),
                metrics: None,
                created_at_unix_ms: 20,
                parent_id: None,
                model_label: None,
            },
            ChatMessage {
                id: m3_id,
                conversation_id: conv_id,
                role: Role::User,
                content: "Turn 2".to_owned(),
                images: Vec::new(),
                reasoning_content: None,
                metrics: None,
                created_at_unix_ms: 30,
                parent_id: None,
                model_label: None,
            },
        ],
        created_at_unix_ms: 10,
        updated_at_unix_ms: 30,
        active_leaf_id: None,
    };

    let forked = conv.fork_up_to(&m2_id, ConversationId::new("conv-fork")?, None, 50)?;
    assert_eq!(forked.messages.len(), 2);
    assert_eq!(forked.title, "Branching Chat (Fork)");
    assert_eq!(forked.messages[0].images.len(), 1);

    let md = export_conversation_markdown(&forked);
    assert!(md.contains("# Branching Chat (Fork)"));
    assert!(md.contains("shot.webp"));
    let json = export_conversation_json(&forked)?;
    let decoded: Conversation = serde_json::from_str(&json)?;
    assert_eq!(decoded, forked);
    assert_eq!(
        sanitize_export_filename(&forked.title, &forked.id, ExportFormat::Markdown),
        "branching-chat-fork-conv-fork.md"
    );

    let removed = conv.truncate_from(&m2_id, true)?;
    assert_eq!(removed, 2);
    assert_eq!(conv.messages.len(), 1);
    assert_eq!(conv.messages[0].id, m1_id);
    Ok(())
}

#[test]
fn theme_mode_defaults_to_dark_toggles_and_roundtrips_json() -> Result<(), Box<dyn Error>> {
    assert_eq!(ThemeMode::default(), ThemeMode::Dark);
    assert_eq!(ThemeMode::ALL, [ThemeMode::Dark, ThemeMode::Light]);
    assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);
    assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);
    assert_eq!(ThemeMode::Dark.to_string(), "dark");
    assert_eq!(ThemeMode::Light.to_string(), "light");

    let dark_json = serde_json::to_string(&ThemeMode::Dark)?;
    let light_json = serde_json::to_string(&ThemeMode::Light)?;
    assert_eq!(dark_json, "\"dark\"");
    assert_eq!(light_json, "\"light\"");
    assert_eq!(
        serde_json::from_str::<ThemeMode>(&dark_json)?,
        ThemeMode::Dark
    );
    assert_eq!(
        serde_json::from_str::<ThemeMode>(&light_json)?,
        ThemeMode::Light
    );

    let cmd = AppCommand::SetThemeMode {
        mode: ThemeMode::Light,
    };
    let cmd_json = serde_json::to_string(&cmd)?;
    assert_eq!(serde_json::from_str::<AppCommand>(&cmd_json)?, cmd);
    Ok(())
}
