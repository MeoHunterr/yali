use std::path::Path;

use yali_core::{BackendKind, ModelDescriptor};

use crate::message::{CoordinatorCommand, FilePickerTarget, UiMessage};
use crate::state::AppState;

impl AppState {
    pub(crate) fn apply_picked_path(&mut self, target: FilePickerTarget, path: String) {
        match target {
            FilePickerTarget::GgufModel => {
                if let Some(stem) = Path::new(&path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    self.gguf_name_input = stem.to_owned();
                }
                self.gguf_path_input = path;
            }
            FilePickerTarget::GgufMmproj => self.studio.gguf_mmproj_input = path,
            FilePickerTarget::ModelMmproj { model_id } => {
                self.mutate_model_capabilities(&model_id, |m| {
                    m.mmproj_path = Some(path);
                    m.supports_vision = true;
                });
            }
            FilePickerTarget::ModelsDirectory => self.default_models_dir_input = path,
            FilePickerTarget::ScanModelsFolder => {
                let context_length = self
                    .active_conversation()
                    .map_or(4096, |c| c.params.context_length);
                self.clear_toast();
                self.dispatch(CoordinatorCommand::ScanModelsFolder {
                    root_dir: path,
                    context_length,
                });
            }
            FilePickerTarget::LlamaBinary => self.llama_binary_input = path,
            FilePickerTarget::ChatAttachment { .. } => {
                if self.studio.pending_attachments.len() >= yali_core::MAX_ATTACHMENTS_PER_TURN {
                    self.show_error(format!(
                        "Maximum {} attachments per turn reached.",
                        yali_core::MAX_ATTACHMENTS_PER_TURN
                    ));
                    return;
                }
                if yali_core::infer_image_mime_type(&path).is_some()
                    && !self.check_vision_attachment_allowed()
                {
                    return;
                }
                self.clear_toast();
                self.dispatch(CoordinatorCommand::LoadAttachment { path });
            }
        }
    }

    pub(crate) fn open_file_picker(&mut self, target: FilePickerTarget) {
        let initial_dir = match &target {
            FilePickerTarget::GgufModel => parent_dir_of(&self.gguf_path_input)
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::GgufMmproj => parent_dir_of(&self.studio.gguf_mmproj_input)
                .or_else(|| parent_dir_of(&self.gguf_path_input))
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::ModelMmproj { model_id } => self
                .models
                .iter()
                .find(|m| &m.id == model_id)
                .and_then(|m| {
                    m.mmproj_path
                        .as_deref()
                        .and_then(parent_dir_of)
                        .or_else(|| parent_dir_of(&m.location))
                })
                .or_else(|| non_empty_trimmed(&self.settings.default_models_dir)),
            FilePickerTarget::ModelsDirectory | FilePickerTarget::ScanModelsFolder => {
                non_empty_trimmed(&self.default_models_dir_input)
                    .or_else(|| non_empty_trimmed(&self.settings.default_models_dir))
            }
            FilePickerTarget::LlamaBinary => parent_dir_of(&self.llama_binary_input),
            FilePickerTarget::ChatAttachment { .. } => None,
        };
        self.dispatch(CoordinatorCommand::OpenFilePicker {
            target,
            initial_dir,
        });
    }

    pub(crate) fn mutate_model_capabilities(
        &mut self,
        model_id: &str,
        mutate: impl FnOnce(&mut ModelDescriptor),
    ) {
        let Some(updated) = self.models.iter_mut().find(|m| m.id == model_id).map(|m| {
            mutate(m);
            m.clone()
        }) else {
            return;
        };
        if self.active_model_id.as_deref() == Some(model_id) {
            let reason = updated.supports_reasoning;
            let vision = updated.is_vision_capable();
            self.mutate_active_params(|p| {
                p.thinking_enabled = reason;
                p.vision_enabled = vision;
            });
        }
        self.dispatch(CoordinatorCommand::UpdateModelCapabilities {
            model_id: updated.id,
            supports_reasoning: updated.supports_reasoning,
            supports_vision: updated.supports_vision,
            mmproj_path: updated.mmproj_path,
        });
    }

    pub(crate) fn handle_capability_or_lifecycle_message(&mut self, message: UiMessage) -> bool {
        match message {
            UiMessage::ToggleModelReasoning { model_id, enabled } => {
                self.mutate_model_capabilities(&model_id, |m| m.supports_reasoning = enabled);
            }
            UiMessage::ToggleModelVision { model_id, enabled } => {
                let needs_mmproj = enabled
                    && self.models.iter().any(|m| {
                        m.id == model_id
                            && m.backend == BackendKind::LlamaServerLocal
                            && m.mmproj_path.as_deref().is_none_or(|p| p.trim().is_empty())
                    });
                if needs_mmproj {
                    self.show_error(
                        "Attach a companion vision mmproj.gguf in Library before enabling Vision.",
                    );
                } else {
                    self.mutate_model_capabilities(&model_id, |m| m.supports_vision = enabled);
                }
            }
            UiMessage::ClearModelMmproj(model_id) => {
                self.mutate_model_capabilities(&model_id, |m| {
                    m.mmproj_path = None;
                    if m.backend == BackendKind::LlamaServerLocal {
                        m.supports_vision = false;
                    }
                });
            }
            UiMessage::ResyncLibraryModels => {
                self.clear_toast();
                self.dispatch(CoordinatorCommand::ResyncLibraryModels);
            }
            UiMessage::SetAutoLoadLastModel(enabled) => {
                self.settings.auto_load_last_model = enabled;
                self.dispatch(CoordinatorCommand::SaveLifecycleSettings {
                    auto_load_last_model: enabled,
                    eject_model_on_exit: self.settings.eject_model_on_exit,
                });
            }
            UiMessage::SetEjectModelOnExit(enabled) => {
                self.settings.eject_model_on_exit = enabled;
                self.dispatch(CoordinatorCommand::SaveLifecycleSettings {
                    auto_load_last_model: self.settings.auto_load_last_model,
                    eject_model_on_exit: enabled,
                });
            }
            _ => return false,
        }
        true
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn parent_dir_of(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_string_lossy().into_owned())
}
