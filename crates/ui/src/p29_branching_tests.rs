use std::sync::Arc;

use iced::widget::text_editor;
use tokio::sync::mpsc;
use yali_core::{BackendKind, GgufMetadata, ModelDescriptor, StreamEvent, UsageStats};

use crate::layout_state::format_model_attribution;
use crate::message::{CoordinatorCommand, UiMessage};
use crate::state::AppState;
use crate::views::chat::markdown_view::normalize_language_label;

fn gguf_model(id: &str, name: &str, quant: &str) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_owned(),
        display_name: name.to_owned(),
        backend: BackendKind::LlamaServerLocal,
        location: format!("/tmp/{id}.gguf"),
        gguf: Some(GgufMetadata {
            architecture: "qwen3".to_owned(),
            quantization: quant.to_owned(),
            parameter_count: 600_000_000,
            context_length: 32_768,
            block_count: 28,
            file_size_bytes: 600_000_000,
            kv_head_count: Some(8),
            kv_key_length: Some(128),
            kv_value_length: Some(128),
        }),
        mmproj_path: None,
        supports_reasoning: false,
        supports_vision: false,
    }
}

fn finish_turn(
    state: &mut AppState,
    rx: &mut mpsc::UnboundedReceiver<CoordinatorCommand>,
    reply: &str,
    ttft_ms: u64,
) -> anyhow::Result<CoordinatorCommand> {
    let mut stream_cmd = None;
    while let Ok(cmd) = rx.try_recv() {
        if matches!(cmd, CoordinatorCommand::StartChatStream { .. }) {
            stream_cmd = Some(cmd);
        }
    }
    let req_id = state
        .active_stream
        .as_ref()
        .map(|s| s.request_id)
        .ok_or_else(|| anyhow::anyhow!("missing active stream"))?;
    let _ = state.update(UiMessage::Stream(StreamEvent::TokenDelta {
        request_id: req_id,
        delta: reply.to_owned(),
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::UsageStats {
        request_id: req_id,
        stats: UsageStats {
            prompt_tokens: 16,
            completion_tokens: 24,
            tokens_per_second: 120.5,
            elapsed_ms: 210,
            ttft_ms: Some(ttft_ms),
        },
    }));
    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id: req_id,
        finish_reason: Some("stop".to_owned()),
    }));
    stream_cmd.ok_or_else(|| anyhow::anyhow!("missing StartChatStream"))
}

#[test]
fn in_place_regenerate_compares_models_and_switches_branches_non_destructively()
-> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    let model_a = gguf_model("gemma-1b", "Gemma 3 1B", "Q4_K_M");
    let model_b = gguf_model("qwen3-06b", "Qwen3-0.6B", "Q8_0");
    assert_eq!(format_model_attribution(&model_b), "Qwen3-0.6B (Q8_0)");
    state.models = vec![model_a.clone(), model_b.clone()];
    state.active_model_id = Some(model_a.id.clone());

    let _ = state.update(UiMessage::NewChat);
    state.set_prompt_text("Explain ownership in Rust");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = finish_turn(&mut state, &mut rx, "Gemma answer", 64)?;
    assert_eq!(
        state.active_entries[1].message.model_label.as_deref(),
        Some("Gemma 3 1B (Q4_K_M)")
    );
    assert_eq!(
        state.active_entries[1]
            .message
            .metrics
            .as_ref()
            .and_then(|m| m.ttft_ms),
        Some(64)
    );

    state.set_prompt_text("Give a short example");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = finish_turn(&mut state, &mut rx, "Gemma follow-up", 48)?;
    assert_eq!(state.active_entries.len(), 4);

    let first_asst_id = state.active_entries[1].message.id.clone();
    state.active_model_id = Some(model_b.id);
    let _ = state.update(UiMessage::RegenerateResponse(first_asst_id.clone()));
    let _ = finish_turn(&mut state, &mut rx, "Qwen answer", 52)?;

    assert_eq!(state.active_entries.len(), 2);
    assert_eq!(state.active_entries[1].message.content, "Qwen answer");
    assert_eq!(
        state.active_entries[1].message.model_label.as_deref(),
        Some("Qwen3-0.6B (Q8_0)")
    );
    let nav = state.active_entries[1]
        .sibling_nav
        .clone()
        .ok_or_else(|| anyhow::anyhow!("missing sibling nav"))?;
    assert_eq!((nav.index, nav.total), (1, 2));
    assert_eq!(nav.prev_id, Some(first_asst_id.clone()));

    while rx.try_recv().is_ok() {}
    let _ = state.update(UiMessage::SwitchBranch(first_asst_id));
    assert_eq!(state.active_entries.len(), 4);
    assert_eq!(state.active_entries[1].message.content, "Gemma answer");
    assert_eq!(state.active_entries[3].message.content, "Gemma follow-up");
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SetActiveLeaf { .. }
    ));
    Ok(())
}

#[test]
fn user_edit_creates_sibling_branch_and_code_copy_feedback_expires() -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut state = AppState::with_command_channel(tx);
    state
        .models
        .push(gguf_model("qwen3-06b", "Qwen3-0.6B", "Q8_0"));
    state.active_model_id = Some("qwen3-06b".to_owned());

    let _ = state.update(UiMessage::NewChat);
    state.set_prompt_text("Original question");
    let _ = state.update(UiMessage::SubmitPrompt);
    let _ = finish_turn(&mut state, &mut rx, "```rs\nfn main() {}\n```", 40)?;
    let orig_user_id = state.active_entries[0].message.id.clone();
    let asst_id = state.active_entries[1].message.id.clone();

    let _ = state.update(UiMessage::CopyCode {
        message_id: asst_id.clone(),
        code_index: 0,
    });
    assert_eq!(state.last_copied_code, Some((asst_id, 0)));
    let seq = state.studio.copy_code_seq;
    let _ = state.update(UiMessage::CodeCopyFeedbackExpired(seq.saturating_sub(1)));
    assert!(state.last_copied_code.is_some());
    let _ = state.update(UiMessage::CodeCopyFeedbackExpired(seq));
    assert!(state.last_copied_code.is_none());

    let _ = state.update(UiMessage::BeginEditMessage(orig_user_id.clone()));
    let _ = state.update(UiMessage::EditDraftAction(text_editor::Action::SelectAll));
    let _ = state.update(UiMessage::EditDraftAction(text_editor::Action::Edit(
        text_editor::Edit::Paste(Arc::new("Edited question".into())),
    )));
    let _ = state.update(UiMessage::ConfirmEditAndRegenerate);
    let _ = finish_turn(&mut state, &mut rx, "Edited answer", 35)?;

    assert_eq!(state.active_entries[0].message.content, "Edited question");
    assert_eq!(
        state.active_entries[0]
            .sibling_nav
            .as_ref()
            .map(|n| (n.index, n.total)),
        Some((1, 2))
    );
    let _ = state.update(UiMessage::SwitchBranch(orig_user_id));
    assert_eq!(state.active_entries[0].message.content, "Original question");
    assert_eq!(
        state.active_entries[1].message.content,
        "```rs\nfn main() {}\n```"
    );

    assert_eq!(normalize_language_label(Some("rs")), "rust");
    assert_eq!(normalize_language_label(Some("rust,no_run")), "rust");
    assert_eq!(normalize_language_label(Some("py")), "python");
    assert_eq!(normalize_language_label(Some("sh")), "bash");
    assert_eq!(normalize_language_label(Some("jsonc")), "json");
    assert_eq!(normalize_language_label(None), "text");
    assert_eq!(normalize_language_label(Some("   ")), "text");
    Ok(())
}
