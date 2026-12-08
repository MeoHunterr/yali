#![allow(clippy::too_many_lines)]

use yali_core::{ImageAttachment, PendingAttachment, Role, TextAttachment};

use crate::message::{CoordinatorCommand, CoordinatorEvent, FilePickerTarget, UiMessage};
use crate::studio_state_tests::{finish_active_turn, studio_boot};

#[test]
fn code_snippet_and_vision_image_attachments_flow() -> anyhow::Result<()> {
    let (mut state, mut rx) = studio_boot();

    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::ChatAttachment {
            allow_images: false,
        },
        path: "/tmp/diagram.png".to_owned(),
    }));
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.message.contains("Vision"))
    );

    let code_att = PendingAttachment::Text(TextAttachment::from_utf8(
        "engine.rs",
        "pub fn tick() {}\n",
    )?);
    let temp_att = PendingAttachment::Text(TextAttachment::from_utf8("drop_me.txt", "temp")?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        code_att,
    )));
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        temp_att,
    )));
    assert_eq!(state.studio.pending_attachments.len(), 2);
    let _ = state.update(UiMessage::RemoveAttachment(1));
    assert_eq!(state.studio.pending_attachments.len(), 1);

    state.set_prompt_text("Audit this module");
    let _ = state.update(UiMessage::SubmitPrompt);
    let cmd = finish_active_turn(&mut state, &mut rx, "Looks clean.")?;
    if let CoordinatorCommand::StartChatStream { request, .. } = cmd {
        assert_eq!(request.messages[0].role, Role::User);
        assert!(
            request.messages[0]
                .content
                .contains("<document name=\"engine.rs\">")
        );
        assert!(
            request.messages[0]
                .content
                .contains("```rust\npub fn tick() {}")
        );
        assert!(request.messages[0].images.is_empty());
    } else {
        anyhow::bail!("expected StartChatStream");
    }

    let _ = state.update(UiMessage::UseModelInChat("vl-local".to_owned()));
    while rx.try_recv().is_ok() {}
    assert!(state.active_model_supports_vision());

    let img_att =
        PendingAttachment::Image(ImageAttachment::from_bytes("frame.webp", b"RIFF1234WEBP")?);
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::AttachmentLoaded(
        img_att,
    )));
    state.set_prompt_text("What is in this frame?");
    let _ = state.update(UiMessage::SubmitPrompt);
    let vl_cmd = finish_active_turn(&mut state, &mut rx, "A render graph.")?;
    if let CoordinatorCommand::StartChatStream { request, .. } = vl_cmd {
        let last_user = request
            .messages
            .last()
            .ok_or_else(|| anyhow::anyhow!("missing user message"))?;
        assert_eq!(last_user.images.len(), 1);
        assert_eq!(last_user.images[0].mime_type, "image/webp");
    } else {
        anyhow::bail!("expected StartChatStream");
    }

    let _ = state.update(UiMessage::SetVisionEnabled(false));
    assert!(!state.active_vision_enabled());
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::ChatAttachment {
            allow_images: false,
        },
        path: "/tmp/blocked.png".to_owned(),
    }));
    assert!(
        state
            .toast_for_active_view()
            .is_some_and(|t| t.message.contains("Vision is turned OFF"))
    );

    let _ = state.update(UiMessage::SetThinkingEnabled(true));
    assert!(state.active_params().thinking_enabled);
    let _ = state.update(UiMessage::ToggleModelReasoning {
        model_id: "coder-text".to_owned(),
        enabled: true,
    });
    let _ = state.update(UiMessage::Coordinator(CoordinatorEvent::PathPicked {
        target: FilePickerTarget::ModelMmproj {
            model_id: "coder-text".to_owned(),
        },
        path: "/models/mmproj-coder.gguf".to_owned(),
    }));
    let coder = state
        .models
        .iter()
        .find(|m| m.id == "coder-text")
        .ok_or_else(|| anyhow::anyhow!("missing coder-text"))?;
    assert!(coder.supports_reasoning);
    assert!(coder.is_vision_capable());
    let _ = state.update(UiMessage::ClearModelMmproj("coder-text".to_owned()));
    let cleared = state
        .models
        .iter()
        .find(|m| m.id == "coder-text")
        .ok_or_else(|| anyhow::anyhow!("missing coder-text"))?;
    assert_eq!(cleared.mmproj_path, None);
    assert!(!cleared.supports_vision);
    Ok(())
}

#[test]
fn image_dimension_parser_handles_webp_vp8_vp8l_and_jpeg_markers() {
    use crate::coordinator_studio::parse_image_dimensions;

    let mut vp8 = vec![0_u8; 30];
    vp8[0..4].copy_from_slice(b"RIFF");
    vp8[8..12].copy_from_slice(b"WEBP");
    vp8[12..16].copy_from_slice(b"VP8 ");
    vp8[23..26].copy_from_slice(&[0x9D, 0x01, 0x2A]);
    vp8[26..28].copy_from_slice(&1920_u16.to_le_bytes());
    vp8[28..30].copy_from_slice(&1080_u16.to_le_bytes());
    assert_eq!(
        parse_image_dimensions("image/webp", &vp8),
        Some((1920, 1080))
    );

    let mut vp8l = vec![0_u8; 25];
    vp8l[0..4].copy_from_slice(b"RIFF");
    vp8l[8..12].copy_from_slice(b"WEBP");
    vp8l[12..16].copy_from_slice(b"VP8L");
    vp8l[20] = 0x2F;
    let packed: u32 = (640 - 1) | ((480 - 1) << 14);
    vp8l[21..25].copy_from_slice(&packed.to_le_bytes());
    assert_eq!(
        parse_image_dimensions("image/webp", &vp8l),
        Some((640, 480))
    );

    let jpeg = [
        0xFF, 0xD8, 0xFF, 0x01, 0xFF, 0xD0, 0xFF, 0xC2, 0x00, 0x0B, 0x08, 0x03, 0x00, 0x04, 0x00,
        0x01,
    ];
    assert_eq!(
        parse_image_dimensions("image/jpeg", &jpeg),
        Some((1024, 768))
    );
}
