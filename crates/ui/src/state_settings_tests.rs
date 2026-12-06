use yali_core::{BackendKind, CoreError, StreamEvent};

use crate::message::{
    ActiveView, CoordinatorCommand, CoordinatorEvent, FilePickerTarget, PendingConfirm,
    RemoteBackendOption, ToastKind, UiMessage,
};
use crate::state_tests::{booted_state, extract_stream_request_id};
use crate::views::chat::markdown_view::find_code_block_by_index;

#[test]
fn updates_offload_sliders_and_validates_vram_fit() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let model_id = "llama3-8b-q4".to_owned();

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 0,
    });
    let zero_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing zero offload plan"))?;
    assert_eq!(zero_plan.n_gpu_layers, 0);
    assert_eq!(zero_plan.estimated_vram_bytes, 0);
    assert!(!zero_plan.fits_entirely_in_vram);
    assert!(zero_plan.validate().is_ok());

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 16,
    });
    let half_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing partial offload plan"))?;
    assert_eq!(half_plan.n_gpu_layers, 16);
    assert!(half_plan.estimated_vram_bytes > 0);
    assert!(!half_plan.fits_entirely_in_vram);
    assert!(half_plan.validate().is_ok());

    let _ = state.update(UiMessage::ModelGpuLayersChanged {
        model_id: model_id.clone(),
        n_gpu_layers: 99,
    });
    let full_plan = state
        .offload_plans
        .get(&model_id)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("missing full offload plan"))?;
    assert_eq!(full_plan.n_gpu_layers, 33);
    assert!(full_plan.fits_entirely_in_vram);
    assert!(full_plan.validate().is_ok());

    let _ = state.update(UiMessage::CommitModelGpuLayers(model_id));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveOffloadPlan { .. }
    ));
    Ok(())
}

#[test]
fn handles_backend_failure_events_and_settings_dispatch() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Trigger backend error");
    let _ = state.update(UiMessage::SubmitPrompt);
    let request_id = extract_stream_request_id(&mut rx)?;

    let _ = state.update(UiMessage::Stream(StreamEvent::Failed {
        request_id,
        error: CoreError::Backend {
            kind: BackendKind::Ollama,
            message: "connection refused".to_owned(),
        },
    }));
    assert!(!state.is_streaming());
    assert_eq!(state.active_entries.len(), 1);
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.kind == ToastKind::Error && t.message.contains("connection refused"))
    );

    let _ = state.update(UiMessage::SwitchView(ActiveView::Settings));
    assert!(state.toast_for_active_view().is_none());

    let _ = state.update(UiMessage::RemoteBackendSelected(RemoteBackendOption(
        BackendKind::OpenAiCompatible,
    )));
    let _ = state.update(UiMessage::RemoteUrlInputChanged(
        "http://127.0.0.1:8080/v1".to_owned(),
    ));
    let _ = state.update(UiMessage::RemoteModelIdInputChanged(
        "qwen2.5-coder".to_owned(),
    ));
    let _ = state.update(UiMessage::SaveRemoteEndpoint);
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::SaveRemoteEndpoint {
            backend: BackendKind::OpenAiCompatible,
            ..
        }
    ));
    Ok(())
}

#[test]
fn toast_dismiss_expiration_and_gguf_picker_autofill() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
        "first error".to_owned(),
    )));
    let first_id = state
        .toast_for_active_view()
        .map(|t| t.id)
        .ok_or_else(|| anyhow::anyhow!("missing toast"))?;

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::Error(
        "second error".to_owned(),
    )));
    let second_id = state
        .toast_for_active_view()
        .map(|t| t.id)
        .ok_or_else(|| anyhow::anyhow!("missing second toast"))?;
    assert_ne!(first_id, second_id);

    let _ = state.update(UiMessage::ToastExpired(first_id));
    assert!(
        state.toast_for_active_view().is_some(),
        "stale toast timer must not dismiss newer toast"
    );
    let _ = state.update(UiMessage::ToastExpired(second_id));
    assert!(state.toast_for_active_view().is_none());

    let _ = state.update(UiMessage::OpenFilePicker(FilePickerTarget::GgufModel));
    assert!(matches!(
        rx.try_recv()?,
        CoordinatorCommand::OpenFilePicker { .. }
    ));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::GgufModel,
        path: "/models/Qwen2.5-7B-Q4_K_M.gguf".to_owned(),
    }));
    assert_eq!(state.gguf_path_input, "/models/Qwen2.5-7B-Q4_K_M.gguf");
    assert_eq!(state.gguf_name_input, "Qwen2.5-7B-Q4_K_M");
    Ok(())
}

#[test]
fn coalesced_stream_batch_preserves_exact_delta_count_and_zero_clone_copy() -> anyhow::Result<()> {
    let (mut state, mut rx) = booted_state();
    state.set_prompt_text("Two code blocks");
    let _ = state.update(UiMessage::SubmitPrompt);
    let request_id = extract_stream_request_id(&mut rx)?;

    let _ = state.update(UiMessage::StreamBatch {
        event: StreamEvent::TokenDelta {
            request_id,
            delta: "Intro:\n```rust\nfn one() {}\n```\n\n```python\nprint(2)\n```\n".to_owned(),
        },
        delta_count: 12,
    });
    assert_eq!(
        state.active_stream.as_ref().map(|s| s.delta_chunks),
        Some(12)
    );

    let _ = state.update(UiMessage::Stream(StreamEvent::Completed {
        request_id,
        finish_reason: Some("stop".to_owned()),
    }));
    let asst = &state.active_entries[1];
    assert_eq!(
        asst.message.metrics.as_ref().map(|m| m.completion_tokens),
        Some(12)
    );
    assert_eq!(
        find_code_block_by_index(asst.markdown.items(), 0).map(str::trim),
        Some("fn one() {}")
    );
    assert_eq!(
        find_code_block_by_index(asst.markdown.items(), 1).map(str::trim),
        Some("print(2)")
    );

    let msg_id = asst.message.id.clone();
    let _ = state.update(UiMessage::CopyCode {
        message_id: msg_id.clone(),
        code_index: 1,
    });
    assert_eq!(state.last_copied_code, Some((msg_id.clone(), 1)));

    let _ = state.update(UiMessage::CopyMessage(msg_id.clone()));
    assert_eq!(state.studio.last_copied_message_id, Some(msg_id));

    let _ = state.update(UiMessage::RequestConfirm(PendingConfirm::DeleteModel(
        "llama3-8b-q4".to_owned(),
    )));
    assert!(state.pending_confirm.is_some());
    let _ = state.update(UiMessage::CancelConfirm);
    assert!(state.pending_confirm.is_none());
    Ok(())
}
